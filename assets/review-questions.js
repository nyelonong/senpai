"use strict";

const LONG_WAIT = 300;
const QUESTION_ICON = "M4 6.500A2.500 2.500 0 016.500 4h11A2.500 2.500 0 0120 6.500v7a2.500 2.500 0 01-2.500 2.500H11l-4.500 4v-4A2.500 2.500 0 014 13.500z";
const talk = {data: null, at: 0, threads: [], own: new Map(), isLost: false, isSending: false, unsure: null, request: null, tick: 0, composer: null};

// ------------------------------------------------------------------- reading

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
const canAsk = () => Boolean(talk.data?.takes && !talk.data.ended && (!PHONE || ACTS));

function ownOf(number) {
  if (!talk.own.has(number)) talk.own.set(number, {isOpen: true, isNew: false, keepsCode: "", card: null, drawn: "", label: null, more: null});
  return talk.own.get(number);
}

function takeQuestions(data) {
  const before = new Map(talk.data?.questions.map((question) => [question.number, question]));
  const fresh = talk.data ? data.questions.filter((question) => !isUnanswered(question) && (!before.has(question.number) || isUnanswered(before.get(question.number)))) : [];
  Object.assign(talk, {data, at: Date.now(), isLost: false, threads: questionThreads(data.questions)});
  for (const {number, follows} of fresh) ownOf(follows ?? number).isNew = true;
  showQuestions();
  if (fresh.length) announceAnswer(fresh.at(-1));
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
async function followQuestions() {
  for (let failures = 0; ;) {
    await untilShown();
    if (state.submitted) return;
    talk.request = new AbortController();
    try {
      const seen = talk.data ? "?seen=" + talk.data.revision : "";
      const response = await fetch(boot.url + "api/questions" + seen, {cache: "no-store", credentials: PHONE ? "same-origin" : "omit", signal: talk.request.signal});
      if (!response.ok) throw new Error("questions " + response.status);
      const data = await response.json();
      if (state.submitted) return;
      takeQuestions(data);
      failures = 0;
      if (!data.can_answer || data.ended) return;
    } catch {
      if (talk.request.signal.aborted) continue;
      failures += 1;
      if (failures > 1 && talk.data && !talk.isLost) { talk.isLost = true; showQuestions(); }
      await new Promise((resolve) => setTimeout(resolve, Math.min(30, 2 ** failures) * 1000));
    }
  }
}

// ------------------------------------------------------------------- sending

// Null means that nobody knows if it was done.
async function postQuestion(address, body) {
  try {
    const response = await postAction(boot.url + "api/" + address, JSON.stringify(body), {credentials: "omit"});
    if (response.ok) return true;
    const {error} = await response.json().catch(() => ({}));
    talk.unsure = null;
    say(response.status === 404 ? "This review is over, so nothing was sent." : error || "senpai could not do this, so nothing was sent.", "error");
  } catch (error) {
    if (!(error instanceof NotSent)) return null;
    say(error.message, "error");
  }
  return false;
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

async function takeBackQuestion(thread) {
  const isGone = await postQuestion("take-back", {number: openTurn(thread).number});
  if (isGone === null) say("No answer came back, so the agent maybe still has your question.", "error");
  if (isGone) say("Question removed.");
}

async function makeItAComment(thread) {
  const {text} = openTurn(thread);
  const isGone = await postQuestion("take-back", {number: openTurn(thread).number});
  if (isGone === false) return;
  addComment(thread.about, text);
  say("It is a comment now. The agent gets it with your decision." + (isGone ? "" : " No answer came back, so the agent maybe has your question too."));
}

function addComment(about, text) {
  if (about.scope === "line") {
    state.threads.push({id: state.nextThreadId++, resolved: false, text, target: about});
    refreshThreads();
    return;
  }
  const field = el("review-comment");
  field.value = [field.value.trim(), (about.scope === "review" ? "" : placeOf(about) + ": ") + text].filter(Boolean).join("\n");
  field.rows = Math.min(4, field.value.split("\n").length);
  keepDraft();
  renderFooter();
  showQuestions();
}

const isInComments = (text) => state.threads.some((thread) => thread.text === text) || reviewText().includes(text);

// --------------------------------------------------------------------- cards

function lineWords({start_line: start, end_line: end, side}) {
  return (start === end ? "line " + start : "lines " + start + "–" + end) + (side === "old" ? " (before)" : "");
}

function placeOf(about) {
  if (about.scope === "line") return about.path.split("/").pop() + ", " + lineWords(about);
  return about.name;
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

function questionCard(thread) {
  const own = ownOf(thread.number);
  const open = openTurn(thread);
  const now = open ? situation(open) : "answered";
  const drawn = JSON.stringify([own.isOpen, thread.turns.map(({number, answer, change}) => [number, answer, change, change && isInComments(change)]), now, longTime(open, now), own.keepsCode, canAsk()]);
  if (own.drawn !== drawn) {
    keepFocus(() => {
      const card = drawCard(thread, own, now);
      if (own.card?.isConnected) own.card.replaceWith(card);
      Object.assign(own, {card, drawn});
    });
  }
  const [text, kind] = labelOf(now, open ? secondsWaited(open, secondsSince()) : 0, own.isNew);
  own.label.textContent = text;
  own.label.className = "state " + kind;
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
    ended: () => [stuck("The agent stopped before it answered.")],
  };
  const [text, ...ways] = parts[now]();
  return ways.length ? [text, make("div", "q-acts", ...ways)] : [text];
}

function proposal(thread, own, change) {
  const box = make("div", "q-suggest", make("b", "", "The agent would change this"), make("p", "", change));
  if (isInComments(change)) box.append(make("p", "done", "In your comments. The agent changes the code after you press Request changes."));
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
  }, "Ask");
  const comment = clickable("tiny", () => writeComment(thread.about), "Write a comment");
  const showWay = () => {
    const isTyping = Boolean(field.value.trim());
    send.hidden = !isTyping || !canAsk();
    comment.hidden = isTyping;
  };
  field.addEventListener("input", showWay);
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

// -------------------------------------------------------------------- places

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
    asked.add(place.first);
    const card = questionCard(thread);
    shown.add(card);
    put(place.anchor, card);
  }
  const host = el("diff");
  for (const card of host.querySelectorAll(".q-card")) if (!shown.has(card)) card.remove();
  for (const row of host.querySelectorAll(".asked")) if (!asked.has(row)) row.classList.remove("asked");
  for (const row of asked) row.classList.add("asked");
  placeComposer(put);
}

function questionPlace(about) {
  return about.scope === "line" ? lineAnchor(about) : null;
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
  if (talk.composer && talk.composer.parentElement !== document.body) document.body.append(talk.composer);
}

function showQuestions() {
  if (talk.composer && !talk.composer.hidden) showComposerWays();
  placeQuestions();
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
  if (thread.about.scope === "line") jumpToLine(thread.about);
  showQuestions();
  own.card?.scrollIntoView({block: isNarrow() ? "center" : "nearest"});
}

const isNarrow = () => matchMedia("(max-width:760px)").matches;

// ------------------------------------------------------------------ composer

function openComposer(target, only) {
  state.pendingTarget = target;
  el("composer-where").textContent = target.scope === "line" ? target.path + ":" + target.start_line +
    (target.end_line === target.start_line ? "" : "-" + target.end_line) + (target.side === "old" ? " (before)" : "") : "About: " + placeOf(target);
  el("composer-text").value = "";
  el("composer").hidden = false;
  talk.only = only;
  showComposerWays();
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
  if (!await sendQuestion({about: target, text}) || state.pendingTarget !== target) return;
  hideComposer();
  state.selection = null;
  paintSelection();
}

function startQuestions() {
  talk.composer = el("composer");
  el("composer-ask").addEventListener("click", askFromComposer);
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) talk.request?.abort();
    showQuestions();
  });
  followQuestions();
}

if (typeof module !== "undefined" && module.exports) module.exports = {questionThreads, situationOf, labelOf};
