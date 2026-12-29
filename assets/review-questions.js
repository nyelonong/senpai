"use strict";

const LONG_WAIT = 300;
const QUESTION_ICON = "M4 6.500A2.500 2.500 0 016.500 4h11A2.500 2.500 0 0120 6.500v7a2.500 2.500 0 01-2.500 2.500H11l-4.500 4v-4A2.500 2.500 0 014 13.500z";
const talk = {data: null, at: 0, threads: [], own: new Map(), isLost: false, outcome: null, isSending: false, unsure: null, request: null, tick: 0, composer: null, strip: null, isListOpen: false, noticeDrawn: "", headDrawn: "", listDrawn: "", listLabels: []};

function questionThreads(questions) {
  const threads = new Map();
  for (const question of questions) {
    const number = question.follows ?? question.number;
    if (!threads.has(number)) threads.set(number, {number, about: question.about, turns: []});
    threads.get(number).turns.push(question);
  }
  return [...threads.values()];
}

const isUnanswered = ({state}) => state !== "answered";
const openTurn = (thread) => thread.turns.find(isUnanswered);

function secondsWaited(question, since) {
  return Math.floor((question.state === "given" ? question.given_age : question.age) + since);
}

function situationOf(question, {data, since, isLost}) {
  if (!isUnanswered(question)) return "answered";
  if (data.ended) return "ended";
  if (isLost) return "lost";
  const isLong = secondsWaited(question, since) >= LONG_WAIT;
  if (question.state === "given") return isLong ? "long" : "given";
  const given = data.questions.find(({state}) => state === "given");
  if (!given && !data.listens) return "away";
  if (given && secondsWaited(given, since) >= LONG_WAIT) return "behind";
  const before = data.questions.filter((other) => isUnanswered(other) && (other === given || other.number < question.number)).length;
  if (before) return before === 1 ? "next" : "later";
  return isLong ? "untaken" : "going";
}

const spokenTime = (seconds) => seconds < 60 ? seconds + " s" : Math.floor(seconds / 60) + " min";

function labelOf(situation, seconds, isNew) {
  const waiting = "Waiting " + spokenTime(seconds);
  return {
    answered: isNew ? ["New answer", "q-new"] : ["Answered", ""], ended: ["No answer", "warn"], lost: ["Not connected", "warn"],
    away: ["Not delivered", "warn"], next: ["Next in line", ""], later: ["In line", ""], behind: ["In line", "warn"],
    given: [waiting, ""], going: [waiting, ""], long: [waiting, "warn"], untaken: [waiting, "warn"],
  }[situation];
}

const secondsSince = () => (Date.now() - talk.at) / 1000;
const situation = (question) => situationOf(question, {data: talk.data, since: secondsSince(), isLost: talk.isLost});
const canAsk = () => Boolean(talk.data?.takes && !talk.data.ended);

function ownOf(number) {
  if (!talk.own.has(number)) talk.own.set(number, {isOpen: true, isNew: false, keepsCode: "", card: null, drawn: "", label: null, more: null});
  return talk.own.get(number);
}

function takeQuestions(data) {
  const before = new Map(talk.data?.questions.map((question) => [question.number, question]));
  const fresh = talk.data ? data.questions.filter((question) => !isUnanswered(question) && (!before.has(question.number) || isUnanswered(before.get(question.number)))) : [];
  Object.assign(talk, {data, at: Date.now(), isLost: false, threads: questionThreads(data.questions)});
  for (const {number, follows} of fresh) ownOf(follows ?? number).isNew = true;
  pauseIfElsewhere(data);
  if (state.dialog && (fresh.length || isApprovalOff())) closeDialog();
  showQuestions();
  if (fresh.length) announceAnswer(fresh.at(-1));
  else if (data.ended && !state.isUnsure) say("");
}

function pauseIfElsewhere({turn}) {
  if (turn > draft.turn && !state.paused) pausePage(PAUSED);
}

function announceAnswer({number, follows, text}) {
  const thread = talk.threads.find((one) => one.number === (follows ?? number));
  el("message").className = "";
  el("message").replaceChildren("The agent answered: " + text + " ", clickable("link", () => goToQuestion(thread), "Show"));
}

function untilShown() {
  return document.hidden ? new Promise((resolve) => document.addEventListener("visibilitychange", () => resolve(untilShown()), {once: true})) : null;
}

// A browser opens only a few connections to one address, so a page that nobody
// looks at holds none.
async function followQuestions(isOnce) {
  for (let failures = 0; ;) {
    await untilShown();
    if (state.submitted) return;
    talk.request = new AbortController();
    try {
      const seen = talk.data && !talk.isLost ? "?seen=" + talk.data.revision : "";
      const response = await readReview("api/questions" + seen, talk.request.signal);
      if (!response.ok && response.status !== 404) throw new Error("questions " + response.status);
      const data = {questions: [], ...talk.data, ...(response.ok ? await response.json() : {ended: "unknown"})};
      if (state.submitted) return;
      takeQuestions(data);
      failures = 0;
      if (data.ended) return learnOutcome();
      if (!data.can_answer) return;
    } catch {
      if (isOnce) return;
      if (talk.request.signal.aborted) continue;
      failures += 1;
      if (failures > 1 && talk.data && !talk.isLost) { talk.isLost = true; showQuestions(); }
      await new Promise((resolve) => setTimeout(resolve, Math.min(30, 2 ** failures) * 1000));
    }
  }
}

async function learnOutcome() {
  if (talk.data.ended === "unknown") return;
  talk.outcome = await askOutcome();
  if (state.submitted) return;
  if (state.isUnsure && talk.outcome.state !== "unknown") say("");
  showQuestions();
}

// Null means that nobody knows if it was done.
async function postQuestion(address, body) {
  let problem = "";
  try {
    const response = await sendChange("api/" + address, JSON.stringify(body));
    if (response.status === 423) return false;
    if (!response.ok) {
      const {error} = await response.json().catch(() => ({}));
      talk.unsure = null;
      problem = response.status === 404 ? "This review is over, so nothing was sent." : error || "senpai could not do this, so nothing was sent.";
    }
  } catch {
    return null;
  }
  if (problem) say(problem, "error");
  return !problem;
}

async function sendQuestion(question) {
  if (talk.isSending) return false;
  const key = JSON.stringify(question);
  if (talk.unsure?.key !== key) talk.unsure = {key, id: crypto.randomUUID()};
  talk.isSending = true;
  lockAskFields(true);
  const isAsked = await postQuestion("ask", {...question, id: talk.unsure.id});
  talk.isSending = false;
  lockAskFields(false);
  if (isAsked === null) say("No answer came back. Try again: senpai asks the same question only once.", "error");
  if (!isAsked) return false;
  talk.unsure = null;
  const isAway = !talk.data.listens && !talk.data.questions.some(({state}) => state === "given");
  say(isAway ? "Kept here. The agent does not listen right now." : "Asked. You can go on reading.");
  return true;
}

function lockAskFields(isLocked) {
  const rows = [...talk.own.values()].flatMap(({more}) => more ? [more] : []);
  for (const {field, send} of [{field: el("composer-text"), send: el("composer-ask")}, ...rows]) {
    field.readOnly = isLocked;
    send.disabled = isLocked;
  }
}

async function takeBack(thread) {
  if (talk.isSending) return false;
  talk.isSending = true;
  const {number, id} = openTurn(thread);
  const isGone = await postQuestion("take-back", {number});
  talk.isSending = false;
  if (isGone && talk.unsure?.id === id) talk.unsure = null;
  return isGone;
}

async function takeBackQuestion(thread) {
  const isGone = await takeBack(thread);
  if (isGone === null) say("No answer came back, so the agent maybe still has your question.", "error");
  if (isGone) say("Question removed.");
}

async function makeItAComment(thread) {
  const {text} = openTurn(thread);
  const isGone = await takeBack(thread);
  if (isGone === false) return;
  if (!isInComments(thread.about, text)) addComment(thread.about, text);
  say("It is a comment now. The agent gets it with your decision." + (isGone ? "" : " No answer came back, so the agent maybe has your question too."));
}

function addComment(about, text) {
  if (about.scope === "line") {
    state.threads.push({id: newId(), resolved: false, text, target: about});
    refreshThreads();
    return;
  }
  const field = el("review-comment");
  field.value = [field.value.trim(), noteOf(about, text)].filter(Boolean).join("\n");
  showAllLines(field);
  keepDraft();
  showQuestions();
}

function showAllLines(field) { field.rows = Math.min(4, field.value.split("\n").length); }

const noteOf = (about, text) => (about.scope === "review" ? "" : placeOf(about) + ": ") + text;

function isInComments(about, text) {
  if (about.scope !== "line") return ("\n" + reviewText() + "\n").includes("\n" + noteOf(about, text) + "\n");
  const place = JSON.stringify(about);
  return state.threads.some((thread) => thread.text === text && JSON.stringify(thread.target) === place);
}

const sectionOf = (about) => state.data.guide.sections.find(({title}) => title === about.name);

function lineWords({start_line: start, end_line: end, side}) {
  return (start === end ? "line " + start : "lines " + start + "–" + end) + (side === "old" ? " (before)" : "");
}

function placeOf(about) {
  if (about.scope === "line") return about.path.split("/").pop() + ", " + lineWords(about);
  if (about.scope === "review") return boot.mode === "document" ? "Whole document" : "Whole change";
  return about.scope === "section" ? sectionOf(about).name : about.name;
}

function questionIcon() {
  const svg = document.createElementNS(SVG, "svg");
  const path = document.createElementNS(SVG, "path");
  path.setAttribute("d", QUESTION_ICON);
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", "q-icon");
  svg.setAttribute("aria-hidden", "true");
  svg.append(path);
  return svg;
}

function threadState(thread) {
  const open = openTurn(thread);
  const now = open ? situation(open) : "answered";
  return {open, now, label: labelOf(now, open ? secondsWaited(open, secondsSince()) : 0, ownOf(thread.number).isNew)};
}

function showLabel(node, [text, kind]) {
  node.textContent = text;
  node.className = "state " + kind;
}

function questionCard(thread) {
  const own = ownOf(thread.number);
  const {open, now, label} = threadState(thread);
  const drawn = JSON.stringify([own.isOpen, thread.turns.map(({number, answer, change}) => [number, answer, change, change && isInComments(thread.about, change)]), now, longTime(open, now), own.keepsCode, canAsk()]);
  if (own.drawn !== drawn) {
    keepFocus(() => {
      const card = drawCard(thread, own, now);
      if (own.card?.isConnected) own.card.replaceWith(card);
      Object.assign(own, {card, drawn});
    });
  }
  showLabel(own.label, label);
  return own.card;
}

function longTime(question, now) {
  if (!["long", "behind", "untaken"].includes(now)) return "";
  const late = now === "behind" ? talk.data.questions.find(({state}) => state === "given") : question;
  return spokenTime(secondsWaited(late, secondsSince()));
}

function drawCard(thread, own, now) {
  own.label = make("span", "state");
  const place = "Your question · " + (thread.about.scope === "line" ? lineWords(thread.about) : placeOf(thread.about));
  const top = clickable("q-top", () => {
    own.isOpen = !own.isOpen;
    if (own.isOpen) own.isNew = false;
    showQuestions();
  }, questionIcon(), make("span", "place", place), own.label);
  top.setAttribute("aria-expanded", String(own.isOpen));
  const card = make("div", "thread-card q-card" + (own.isOpen ? "" : " folded"), top);
  card.dataset.question = String(thread.number);
  if (!own.isOpen) {
    card.append(make("span", "q-line", thread.turns[0].text));
    return card;
  }
  const said = thread.turns.flatMap(({text, answer}) => [make("p", "q-you", text), ...(answer ? [make("div", "q-agent", make("small", "", "Agent"), make("p", "", answer))] : [])]);
  card.append(make("div", "q-turns", ...said));
  if (now !== "answered") card.append(...waitingPart(thread, now));
  const change = thread.turns.findLast((turn) => turn.change)?.change;
  if (change) card.append(proposal(thread, own, change));
  own.more ||= followUp(thread, own);
  own.more.showWay();
  if (own.more.field.value.trim() || (canAsk() && now === "answered")) card.append(own.more.row);
  return card;
}

function waitingPart(thread, now) {
  const back = clickable("tiny", () => takeBackQuestion(thread), "Take it back");
  const comment = clickable("tiny", () => makeItAComment(thread), "Make it a comment");
  const quiet = (text) => make("div", "q-wait quiet", make("i", ""), text);
  const stuck = (text) => make("div", "q-stuck", text);
  const time = longTime(openTurn(thread), now);
  const parts = {
    given: () => [make("div", "q-wait", make("i", ""), "The agent has your question."), back],
    going: () => [quiet("Your question goes to the agent."), back],
    next: () => [quiet("The agent takes this one next."), back],
    later: () => [quiet("The agent takes this one after your earlier questions."), back],
    behind: () => [stuck("The agent has an earlier question for " + time + ". This one waits until that one has an answer."), comment, back],
    long: () => [stuck("No answer for " + time + ". The agent has your question, but senpai cannot see if it still works on it."), comment, back],
    untaken: () => [stuck("The agent did not take your question for " + time + ". senpai cannot see if it still works."), comment, back],
    away: () => [stuck("The agent does not listen right now, so it does not have your question. It gets it when it listens again."), comment, back],
    lost: () => [stuck("This page cannot reach senpai, so it cannot tell if the agent answered. It tries again by itself.")],
    ended: () => [stuck(talk.data.ended === "unknown" ? "This page did not hear if the agent answered." : "The review ended before the agent answered.")],
  };
  const [text, ...ways] = parts[now]();
  return ways.length ? [text, make("div", "q-acts", ...ways)] : [text];
}

function proposal(thread, own, change) {
  const box = make("div", "q-suggest", make("b", "", "The agent would change this"), make("p", "", change));
  if (isInComments(thread.about, change)) box.append(make("p", "done", "In your comments. The agent changes the code after you press Request changes."));
  else if (own.keepsCode === change) box.append(make("p", "done", "You keep the code as it is."));
  else if (!talk.data.ended) box.append(make("div", "q-acts",
    clickable("tiny primary", () => { own.isNew = false; addComment(thread.about, change); say("Comment added. The agent gets it with your decision."); }, "Add to my comments"),
    clickable("tiny", () => { own.isNew = false; own.keepsCode = change; showQuestions(); }, "Keep the code")));
  return box;
}

// The row stays the same node, so a card that changes takes no typed word away.
function followUp(thread, own) {
  const field = make("textarea", "");
  field.rows = 1;
  field.placeholder = "Ask more";
  field.setAttribute("aria-label", "Ask more about this answer");
  const send = clickable("tiny primary", async () => {
    const text = field.value.trim();
    if (!text || !await sendQuestion({follows: thread.number, text})) return;
    field.value = "";
    showWay();
    showUnsavedNotice();
  }, "Ask");
  const comment = clickable("tiny", () => writeComment(thread.about), "Write a comment");
  const showWay = () => {
    const isTyping = Boolean(field.value.trim());
    send.hidden = !isTyping || !canAsk();
    comment.hidden = isTyping;
  };
  field.addEventListener("input", () => { showWay(); showUnsavedNotice(); });
  field.addEventListener("focus", () => { if (own.isNew) { own.isNew = false; showQuestions(); } });
  showWay();
  return {row: make("div", "q-more", field, send, comment), field, send, showWay};
}

function writeComment(about) {
  if (about.scope === "line") return openComposer(about, "comment");
  const field = el("review-comment");
  if (!field.value.trim() && about.scope !== "review") field.value = placeOf(about) + ": ";
  field.focus();
}

function keepFocus(change) {
  const active = document.activeElement;
  change();
  if (active !== document.activeElement && active?.isConnected) active.focus({preventScroll: true});
}

function putAfter(before, node) {
  if (before.nextElementSibling !== node) keepFocus(() => before.after(node));
  return node;
}

function lastCommentCard(anchor) {
  let last = anchor;
  while (last.nextElementSibling?.matches(".thread-card:not(.q-card)")) last = last.nextElementSibling;
  return last;
}

function placeQuestions() {
  if (!state.data) return;
  const ends = new Map();
  const shown = new Set();
  const asked = new Set();
  const put = (anchor, node) => ends.set(anchor, putAfter(ends.get(anchor) || lastCommentCard(anchor), node));
  for (const thread of talk.threads) {
    const place = questionPlace(thread.about);
    if (!place) continue;
    if (place.first) asked.add(place.first);
    const card = questionCard(thread);
    shown.add(card);
    put(place.anchor, card);
  }
  const host = el("diff");
  for (const card of host.querySelectorAll(".q-card")) if (!shown.has(card)) card.remove();
  for (const row of host.querySelectorAll(".asked")) if (!asked.has(row)) row.classList.remove("asked");
  for (const row of asked) row.classList.add("asked");
  placeComposer(put);
  if (talk.strip?.children.length === 1) talk.strip.remove();
  if (isSectionView()) markSection(host);
}

function questionPlace(about) {
  const host = el("diff");
  if (about.scope === "line") return lineAnchor(about);
  if (about.scope === "review") return {anchor: questionStrip(host)};
  if (!isSectionView()) return null;
  if (isStoryView()) return about.id === state.story.open ? {anchor: host.querySelector(".story-code").firstElementChild} : null;
  const {section, look} = currentSection();
  if (about.scope === "section") return section.title === about.name ? {anchor: host.querySelector(".guide-lead")} : null;
  return look.part === about.id ? {anchor: host.querySelector(".guide-pane").querySelector("p")} : null;
}

// Questions about everything stand above it, after a start that nobody sees.
function questionStrip(host) {
  if (!talk.strip) {
    const start = make("i", "");
    start.hidden = true;
    talk.strip = make("div", "q-strip", start);
  }
  if (host.firstElementChild !== talk.strip) keepFocus(() => host.prepend(talk.strip));
  return talk.strip.firstElementChild;
}

function askButton(about) {
  const label = "Ask about " + placeOf(about);
  const button = clickable("q-ask", () => openComposer(about, "ask"), questionIcon(), "Ask");
  button.setAttribute("aria-label", label);
  button.title = label;
  return button;
}

function offerAsk(place, about) {
  const button = place.querySelector(".q-ask");
  if (canAsk() && !button) place.append(askButton(about));
  if (!canAsk()) button?.remove();
}

function threadsOf({id, code}) {
  return talk.threads.filter(({about}) => about.scope === "part" ? about.id === id : about.scope === "line" && code.some((shown) => holdsLine(shown, about)));
}

function questionBadge(threads) {
  if (!threads.length) return null;
  return {text: threads.length > 1 ? threads.length + " ?" : "?", isNew: threads.some(({number}) => ownOf(number).isNew)};
}

function markSection(host) {
  if (isStoryView()) {
    const part = guidePart(state.story.open);
    if (part) offerAsk(host.querySelector(".story-say"), {scope: "part", id: part.id, name: part.name});
    tellBoxes();
    return;
  }
  const {section, look} = currentSection();
  offerAsk(host.querySelector(".guide-left").querySelector("h2"), {scope: "section", name: section.title});
  offerAsk(host.querySelector(".guide-pane").querySelector("h2"), {scope: "part", id: look.part, name: guidePart(look.part).name});
  for (const part of state.data.guide.parts) {
    for (const key of ["part-", "gate-"]) for (const box of host.querySelectorAll('[data-key="' + key + part.id + '"]')) markBox(box, threadsOf(part));
  }
}

function markBox(box, threads) {
  const badge = box.querySelector(".q-badge");
  const shown = questionBadge(threads);
  if (!shown) { badge?.remove(); return; }
  const node = badge || make("span", "");
  node.className = "q-badge" + (shown.isNew ? " new" : "");
  node.textContent = shown.text;
  node.title = shown.isNew ? "New answer" : countOf(threads.length, "question");
  if (!badge) box.append(node);
}

function holdsLine({file_index: index, side, lines, rows}, {repository, path, side: asked, start_line: line}) {
  const file = state.files[index];
  return file.path === path && file.repository === repository && (side === "before") === (asked === "old") && line >= lines[0] && line < lines[0] + rows.length;
}

function renderQuestionHead() {
  if (!talk.data) return;
  const fresh = talk.threads.filter(({number}) => ownOf(number).isNew).length;
  const drawn = JSON.stringify([canAsk(), talk.data.takes, isNarrow(), talk.threads.length, fresh, talk.isListOpen]);
  if (talk.headDrawn === drawn) return;
  talk.headDrawn = drawn;
  const nodes = [];
  if (!talk.data.takes && !talk.data.ended) nodes.push(make("span", "none", "This agent takes no questions"));
  if (canAsk()) {
    const all = boot.mode === "document" ? "document" : "change";
    nodes.push(clickable("q-ask", () => openComposer({scope: "review"}, "ask"), questionIcon(), "Ask about the " + (isNarrow() ? "" : "whole ") + all));
  }
  if (talk.threads.length) {
    const count = clickable("", () => { talk.isListOpen = !talk.isListOpen; showQuestions(); }, countOf(talk.threads.length, "question"));
    count.id = "q-count";
    count.setAttribute("aria-expanded", String(talk.isListOpen));
    if (fresh) count.append(make("span", "q-new", fresh + " new"));
    nodes.push(count);
  }
  el("q-head").replaceChildren(...nodes);
}

function renderQuestionList() {
  const list = el("q-list");
  list.hidden = !talk.isListOpen || !talk.threads.length;
  if (list.hidden) { talk.listDrawn = ""; return; }
  const drawn = JSON.stringify(talk.threads.map(({number}) => number));
  if (talk.listDrawn !== drawn) {
    talk.listDrawn = drawn;
    drawQuestionList(list);
  }
  talk.threads.forEach((thread, index) => showLabel(talk.listLabels[index], threadState(thread).label));
}

function drawQuestionList(list) {
  list.style.setProperty("--q-top", el("q-head").getBoundingClientRect().bottom + 8 + "px");
  talk.listLabels = talk.threads.map(() => make("span", ""));
  const rows = talk.threads.map((thread, index) => {
    const go = () => goToQuestion(talk.threads.find(({number}) => number === thread.number));
    const row = make("tr", "", make("td", "", clickable("", () => {}, thread.turns[0].text)), make("td", "", placeOf(thread.about)), make("td", "", talk.listLabels[index]));
    row.addEventListener("click", go);
    return row;
  });
  const head = make("thead", "", make("tr", "", ...["Question", "About", "State"].map((name) => make("th", "", name))));
  const close = clickable("tiny", () => { talk.isListOpen = false; showQuestions(); }, "Close");
  list.replaceChildren(make("div", "panel-head", make("h2", "", "Your questions"), close), make("table", "", head, make("tbody", "", ...rows)));
}

// The box to write in opens where the answer will be, so it never covers what
// the question is about.
function placeComposer(put) {
  const {composer} = talk;
  if (!composer || composer.hidden || !state.pendingTarget) return;
  const place = questionPlace(state.pendingTarget);
  composer.classList.toggle("here", Boolean(place));
  if (place) put(place.anchor, composer);
  else if (composer.parentElement !== document.body) keepFocus(() => document.body.append(composer));
}

function parkQuestions() {
  talk.strip?.remove();
  if (talk.composer && talk.composer.parentElement !== document.body) document.body.append(talk.composer);
}

function showQuestions() {
  if (talk.composer && !talk.composer.hidden) showComposerWays();
  placeQuestions();
  renderQuestionHead();
  renderQuestionList();
  renderFooter();
  clearTimeout(talk.tick);
  const waiting = talk.data && !talk.data.ended && !talk.isLost ? talk.data.questions.filter(isUnanswered) : [];
  if (!waiting.length || document.hidden) return;
  const isYoung = waiting.some((question) => secondsWaited(question, secondsSince()) < 60);
  talk.tick = setTimeout(showQuestions, isYoung ? 1000 : 15000);
}

function goToQuestion(thread) {
  const own = ownOf(thread.number);
  own.isOpen = true;
  own.isNew = false;
  talk.isListOpen = false;
  showPlace(thread.about);
  showQuestions();
  own.card?.scrollIntoView({block: isNarrow() ? "center" : "nearest"});
}

const partsOf = ({boxes, gates, steps, reasons, knobs}) => [...(boxes || []), ...(gates || []), ...[steps, reasons, knobs].flatMap((list) => (list || []).map(({part}) => part))];

function showPlace(about) {
  const {sections, parts} = state.data.guide || {};
  if (about.scope === "section") return setReviewView("section-" + sections.indexOf(sectionOf(about)));
  const part = !isLinked() ? null : about.scope === "part" ? guidePart(about.id) : about.scope === "line" ? parts.find(({code}) => code.some((shown) => holdsLine(shown, about))) : null;
  if (part) return showPart(part);
  if (about.scope === "line") jumpToLine(about);
}

function showPart({id, kind}) {
  if (isStory()) {
    setReviewView("story");
    openBox(id);
    return;
  }
  const {sections} = state.data.guide;
  const isHere = isSectionView() && partsOf(currentSection().section).includes(id);
  if (!isHere) setReviewView("section-" + sections.findIndex((section) => partsOf(section).includes(id)));
  choose((look) => ({part: id, key: null, ...(currentSection().section.kind === "map" ? {isAfter: isInVersion(kind, look.isAfter) ? look.isAfter : !look.isAfter} : {})}));
}

const narrowWindow = () => matchMedia("(max-width:760px)");
const isNarrow = () => narrowWindow().matches;

const openQuestions = () => talk.data ? talk.data.questions.filter(isUnanswered) : [];
const isApprovalOff = () => Boolean(talk.data && (talk.data.changed || talk.data.ended));

function typedBoxes() {
  const target = state.pendingTarget;
  const composer = target ? [{about: target, field: el("composer-text"), isQuestion: target.scope !== "line"}] : [];
  const more = talk.threads.map((thread) => ({thread, about: thread.about, field: ownOf(thread.number).more?.field, isQuestion: true}));
  return [...composer, ...more].filter(({field}) => field?.value.trim());
}

const questionWords = (boxes) => boxes.filter(({isQuestion}) => isQuestion).map(({about, field}) => "Question about " + placeOf(about) + "\n" + field.value.trim());

function showUnsavedNotice() {
  const text = [draft.problem, typedBoxes().some(({isQuestion}) => isQuestion) ? "Your question is not saved until you ask it." : ""].filter(Boolean).join(" ");
  if (el("unsaved").textContent !== text) el("unsaved").textContent = text;
  el("unsaved").hidden = !text || Boolean(state.paused || talk.data?.ended);
}

function askToWait(approveAnyway) {
  const open = openQuestions().length;
  if (!open) return false;
  openDialog(countOf(open, "question") + (open === 1 ? " has" : " have") + " no answer yet", "If you approve now, you will not see the answer" + (open === 1 ? "." : "s."),
    [{label: "Wait", primary: true, run: () => {}}, {label: "Approve without " + (open === 1 ? "it" : "them"), run: approveAnyway}]);
  return true;
}

function questionsAsComments() {
  return openQuestions().map(({about, text}) => {
    const isLine = about.scope === "line";
    const place = isLine || about.scope === "review" ? "" : " about " + placeOf(about);
    return {text: "Question without an answer" + place + ": " + text, target: isLine ? about : {scope: "review"}};
  });
}

const ENDS = {
  stopped: {
    first: "This review is over, and nothing is approved.",
    unknown: "This review is over, because the command of your agent stopped. Nothing is approved.",
  },
  cancelled: {
    first: "This review is over, and nothing is approved.",
    recorded: "This review was cancelled or ran out of time. Nothing is approved.",
  },
  "approve": {
    first: "An approval was sent. It counts after a last check that nothing changed.",
    recorded: "This review is over. It was approved.",
    refused: "This review is over. The approval did not count, so nothing is approved.",
    unknown: "An approval was sent, but this page cannot tell if it counts. Ask your agent.",
  },
  "request-changes": {
    first: "A request for changes was sent.",
    recorded: "This review is over. Changes were requested.",
    refused: "A request for changes was sent, but it failed. Your agent may not have the comments.",
    unknown: "A request for changes was sent, but this page cannot tell if your agent has it. Ask your agent.",
  },
  unknown: {first: "This review is over, but this page did not hear how it ended. Ask your agent."},
};

function endWords(ended, outcome) {
  const words = ENDS[ended] || ENDS.unknown;
  return [words[outcome?.state] || words.first, outcome?.reason].filter(Boolean).join(" ");
}

function renderQuestionLimits() {
  const {changed, ended} = talk.data || {};
  const paused = ended ? "" : state.paused;
  document.body.classList.toggle("paused", Boolean(paused));
  const open = openQuestions().length;
  if (open && !ended) el("counts").textContent = [el("counts").textContent, countOf(open, "question") + " waiting"].filter(Boolean).join(", ");
  showUnsavedNotice();
  if (ended) for (const id of ["changes", "cancel", "review-comment"]) el(id).disabled = true;
  if (isApprovalOff()) {
    el("approve").disabled = true;
    el("banner").hidden = true;
  }
  const notice = el("q-notice");
  notice.hidden = !isApprovalOff() && !paused;
  const drawn = JSON.stringify([changed, ended, talk.outcome, isNarrow(), paused]);
  if (talk.noticeDrawn === drawn) return;
  talk.noticeDrawn = drawn;
  if (paused || isNarrow()) document.querySelector("footer").prepend(notice);
  else document.querySelector("header").after(notice);
  const [what, shown] = boot.mode === "document" ? ["document", "text"] : ["code", "code"];
  if (ended) notice.replaceChildren(make("span", "", endWords(ended, talk.outcome) + " You can still read everything here."), clickable("", copyTalk, "Copy my comments and questions"));
  else if (paused) notice.replaceChildren(make("span", "", paused), clickable("primary", activate, "Continue here"));
  else if (changed) notice.replaceChildren(make("span", "", "The " + what + " changed after you opened this review. This page shows the old " + shown + ", so you cannot approve it."),
    clickable("", () => askForNewReview("The " + what + " changed during the review. Open a new review for the " + shown + " as it is now."), "Ask for a new review"));
}

function askForNewReview(text) {
  if (!reviewText().includes(text)) addComment({scope: "review"}, text);
  requestChanges();
}

async function copyTalk() {
  const comments = [...state.threads.map(({target, text}) => threadLocation(target) + "\n" + text), reviewText()];
  const questions = talk.threads.map(({about, turns}) => ["Question about " + placeOf(about), ...turns.flatMap(({text, answer, change}) =>
    [text, "Answer: " + (answer || "none"), ...(change ? ["The agent would change this: " + change] : [])])].join("\n"));
  try {
    await navigator.clipboard.writeText([...comments, ...questions].filter(Boolean).join("\n\n"));
    say("Copied.");
  } catch {
    say("Your browser did not let senpai copy. Select the text on this page instead.", "error");
  }
}

function openComposer(target, only) {
  state.pendingTarget = target;
  el("composer-where").textContent = target.scope === "line" ? target.path + ":" + target.start_line +
    (target.end_line === target.start_line ? "" : "-" + target.end_line) + (target.side === "old" ? " (before)" : "") : "About: " + placeOf(target);
  el("composer-text").value = "";
  el("composer").hidden = false;
  talk.only = only;
  showComposerWays();
  showUnsavedNotice();
  placeQuestions();
  el("composer-text").focus({preventScroll: true});
  el("composer").scrollIntoView({block: isNarrow() ? "center" : "nearest"});
  say("");
}

function showComposerWays() {
  const takesComment = talk.only !== "ask";
  const takesQuestion = talk.only !== "comment" && canAsk();
  el("composer-save").hidden = !takesComment;
  el("composer-ask").hidden = !takesQuestion;
  el("composer-text").placeholder = !takesQuestion ? "What should change?" : takesComment ? "A question or a comment" : "What do you want to know?";
}

async function askFromComposer() {
  const text = el("composer-text").value.trim();
  if (!text) { say("A question needs text.", "warn"); el("composer-text").focus(); return; }
  const target = state.pendingTarget;
  const about = target.scope === "part" ? {scope: "part", name: target.id} : target;
  if (!await sendQuestion({about, text}) || state.pendingTarget !== target) return;
  hideComposer();
  state.selection = null;
  paintSelection();
}

function learnIfPaused() {
  if (boot.keepsDraft && !document.hidden && talk.data && !talk.data.can_answer && !talk.data.ended) followQuestions(true);
}

function startQuestions() {
  talk.composer = el("composer");
  el("composer-ask").addEventListener("click", askFromComposer);
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) talk.request?.abort();
    showQuestions();
    learnIfPaused();
  });
  // Two windows can both be visible.
  window.addEventListener("focus", learnIfPaused);
  followQuestions();
}

if (typeof module !== "undefined" && module.exports) module.exports = {questionThreads, situationOf, labelOf};
