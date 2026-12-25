const canChangeState = BASE === "/";
const MOST_CHARS = 200;
const STATES = {
  parked: {verb: "Park", busy: "Parking…", said: " is parked."},
  done: {verb: "Finish", busy: "Finishing…", said: " is finished."},
  dropped: {verb: "Drop", busy: "Dropping…", said: " is dropped."},
};
const PARK_REASONS = ["Waits for somebody", "Other work first", "Now and then"];
const REFUSED = {
  open: "A task opened in the meantime, so nothing is changed.",
  unread: "Your answer to a task is not read yet, so nothing is changed.",
  questions: "The closing questions changed in the meantime, so nothing is changed.",
  moved: "This work changed in the meantime, so nothing is changed.",
};

const isLeft = task => !["done", "later"].includes(task.group);
const isUnread = task => Boolean(task.answer && !task.answer.read);
const isReady = work => isOpen(work) && work.tasks.length > 0 && !work.tasks.some(isLeft);
const agoText = minutes => minutes < 1 ? "just now" : age(minutes) + " ago";
const tasksWord = number => number + (number === 1 ? " task" : " tasks");
const workOf = id => works?.works.find(work => work.id === id && !work.error);
const waysOut = work => !canChangeState || work.state === "closed" ? [] : work.state === "parked" ? ["done", "dropped"]
  : isReady(work) ? ["parked", "dropped"] : ["parked", "done", "dropped"];

function stateText(work) {
  if (work.state === "active") return "";
  const name = work.state === "parked" ? "Parked" : work.outcome === "dropped" ? "Dropped" : "Finished";
  return name + (work.note ? ": " + work.note : "");
}

const facts = (rows, kind = "") => rows.length ? el("ul", ("facts " + kind).trim(), ...rows) : null;
const fact = (name, value) => el("li", "", el("span", "", name), el("span", "", value));
const andMore = names => names[0] + (names.length > 1 ? " and " + (names.length - 1) + " more" : "");

// The scan of the programs costs more than the other data, so it runs only for an open box.
function programFacts(work) {
  const rows = new Map((work.repos || []).map(repo => [repo, fact("Keeps running in " + folder(repo), "Looking…")]));
  if (!rows.size) return [];
  ask("running").then(({status, body}) => {
    const data = status === 200 ? JSON.parse(body) : null;
    for (const [repo, row] of rows) {
      const programs = data?.projects.find(project => project.path === repo)?.programs || [];
      const names = programs.filter(program => !["agent", "other"].includes(program.kind)).map(programName);
      if (names.length) row.lastChild.textContent = listed(names);
      else if (data && !data.problems.length) row.lastChild.textContent = "No service";
      else row.remove();
    }
  }).catch(() => rows.forEach(row => row.remove()));
  return [...rows.values()];
}

function stopText(agent, work) {
  if (agent.told) return "Told to stop";
  if (!agent.can_be_told) return "Tell it to stop";
  return work.state === "active" ? "senpai tells it to stop" : "Not told yet";
}

function toldRow(agent, work) {
  const text = el("span", "", el("span", agent.told ? "" : "red", stopText(agent, work)), " · " + agent.project + " · " + agent.agent);
  const row = askingRow(agent, "#");
  return listRow({...row, name: row.title, end: age(agent.minutes), mark: logo(agent.agent), sub: text});
}

const openAgents = (agents, work) => agents.filter(agent => agent.work?.id === work.id && agent.minutes < QUIET_MINUTES);

function stateFacts(work, to) {
  const mine = work.tasks.filter(task => task.group === "you").map(task => task.name);
  const unread = work.tasks.filter(isUnread).map(task => task.name);
  return facts([
    ...openAgents(works.agents, work).map(agent => fact(agent.agent + ({working: " works on it", asking: " waits for you"}[agent.state] || " has it open"), stopText(agent, work))),
    mine.length ? fact(tasksWord(mine.length) + (mine.length === 1 ? " waits" : " wait") + " for you", andMore(mine)) : null,
    unread.length && to === "parked" ? fact("Your answer is not read yet", andMore(unread)) : null,
    ...programFacts(work),
  ].filter(Boolean));
}

function lead(work, to) {
  const left = work.tasks.filter(task => !isDone(task)).length;
  if (to === "parked") return el("p", "", (work.tasks.some(task => ["you", "answered"].includes(task.group)) ? "It leaves For you. " : "") + "Its tasks stay as they are.");
  if (to === "dropped") return el("p", "", left ? left + " of " + work.tasks.length + " tasks are not done. They stay in it, and you can reopen it." : "You can reopen it.");
  const later = work.tasks.filter(task => task.group === "later").length;
  const tasks = later ? tasksWord(later) + (later === 1 ? " stays" : " stay") + " for later." : work.tasks.length ? "All tasks are done." : "It has no tasks.";
  return el("p", "goal", work.goal ? el("b", "", "Goal: " + work.goal.replace(/[.]$/, "") + ".") : "", (work.goal ? " " : "") + tasks);
}

function line(label, placeholder, value) {
  const text = el("textarea");
  text.rows = 1;
  text.placeholder = placeholder;
  text.setAttribute("aria-label", label);
  text.value = value;
  text.addEventListener("input", () => { if (/\n/.test(text.value)) text.value = text.value.replace(/\n+/g, " "); });
  return text;
}

const lineOf = text => text ? text.value.trim().replace(/\s+/g, " ") : "";

// `host` shows one step at a time: show(title, parts) replaces it, turnTo(state) goes to another change, close() ends it.
function stateForm(work, to, host, swap = null, notice = "") {
  const before = notice ? el("p", "notice", notice) : null;
  before?.setAttribute("role", "alert");
  const cancel = quietButton(swap ? "Back" : "Cancel", swap ? () => limitStep(swap.work, swap.limit, swap.active, host) : host.close);
  const other = next => button(STATES[next].verb + " it", () => host.turnTo(next));
  const left = work.tasks.filter(isLeft);
  if (to === "done" && left.length) {
    const row = task => el("li", "", taskLink(work, task, host, el("span", "", task.name), el("span", "", LABELS[task.group])));
    return host.show(work.title + " is not finished yet", [before, el("p", "", tasksWord(left.length) + (left.length === 1 ? " is" : " are") + " still open."),
      facts(left.map(row), "tasks"), el("div", "choices", cancel, work.state === "active" ? other("parked") : null, other("dropped"))]);
  }
  const unread = to !== "parked" && work.tasks.find(isUnread);
  if (unread) {
    const row = taskLink(work, unread, host, el("span", "", unread.name), el("span", "", "answered " + agoText(minutesSince(unread.answer.at))));
    return host.show("No agent has read your answer yet", [before, el("p", "", "If " + work.title + " ends now, no agent gets it. Give this to an agent first:"),
      handOver("Continue task " + unread.id + " of " + work.id + " in senpai", "Message"), facts([el("li", "", row)]),
      el("div", "choices", cancel, work.state === "active" ? other("parked") : null)]);
  }

  const {verb, busy, said} = STATES[to];
  const label = swap ? "Park and resume" : verb;
  const key = "state " + work.id + " " + to;
  const draft = readDraft(key);
  let option = PARK_REASONS.includes(draft?.option) ? draft.option : null;
  const questions = to === "parked" ? [] : works.close_questions || [];
  const note = to === "done" ? null : line("Reason", to === "parked" ? "Add a note, or write your own reason" : questions.length ? "" : "Why does it stop?", draft?.note || "");
  const picks = to !== "parked" ? [] : PARK_REASONS.map(reason => button(reason, () => {
    option = option === reason ? null : reason;
    change();
  }));
  const fields = questions.map(question => line(question, "", draft?.answers?.[question] || ""));
  const texts = [note, ...fields].filter(Boolean);
  const error = el("p", "error");
  error.setAttribute("role", "alert");
  const reason = () => [option, lineOf(note)].filter(Boolean).join(": ");
  let isSending = false;

  const send = button(label, async () => {
    isSending = true;
    show("");
    const body = swap ? {work: swap.work.id, from: swap.work.state, to: "active", first: {work: work.id, note: reason()}}
      : {work: work.id, from: work.state, to, note: reason(), answers: questions.map((question, i) => [question, lineOf(fields[i])])};
    const answer = await changeState(body);
    isSending = false;
    if (!answer.problem) {
      keepDraft(key, null);
      host.close();
      const title = list.querySelector(".about");
      if (title) title.open = false;
      toast(swap ? work.title + " is parked, " + swap.work.title + " is active." : work.title + said);
      return drawWork();
    }
    show(capital(answer.problem));
    if (!answer.reason && !answer.limit) return;
    await refresh();
    const now = workOf(work.id);
    const next = swap && workOf(swap.work.id);
    if (next && next.state !== "active" && answer.limit) return limitStep(next, answer.limit, answer.active, host);
    if (now && !swap && waysOut(now).concat(isReady(now) ? "done" : []).includes(to)) return stateForm(now, to, host, null, REFUSED[answer.reason]);
    host.close();
    toast(capital(answer.problem));
  });
  send.className = to === "dropped" ? "danger" : "primary";

  function show(problem) {
    const most = Math.max([...reason()].length, ...fields.map(field => [...lineOf(field)].length));
    picks.forEach((node, i) => node.setAttribute("aria-pressed", String(PARK_REASONS[i] === option)));
    error.textContent = most > MOST_CHARS ? "Keep it to " + MOST_CHARS + " characters. This is " + (most - MOST_CHARS) + " too long." : problem;
    for (const node of [...picks, ...texts, cancel]) node.disabled = isSending;
    send.disabled = isSending || most > MOST_CHARS || Boolean(note && !reason()) || fields.some(field => !lineOf(field));
    send.textContent = isSending ? busy : label;
  }
  function change() {
    const answers = Object.fromEntries(questions.map((question, i) => [question, fields[i].value]));
    keepDraft(key, {option, note: note?.value || "", answers});
    show("");
  }
  texts.forEach(node => node.addEventListener("input", change));
  show("");
  host.show(swap ? "Park " + work.title + ", and resume " + swap.work.title + "?" : verb + " " + work.title + "?", [before, lead(work, to), stateFacts(work, to),
    picks.length ? el("div", "answers", ...picks) : null, note && questions.length ? el("label", "", "Why does it stop?") : null, note,
    ...questions.flatMap((question, i) => [el("label", "", question), fields[i]]), error, el("div", "choices", cancel, send),
    PHONE ? el("p", "face", "Your phone asks for Face ID.") : null]);
}

const changeState = body => send("work-state", body);

function taskLink(work, task, host, ...parts) {
  const node = link("", "#" + work.id + "/" + task.id, ...parts);
  node.addEventListener("click", host.close);
  return node;
}

function limitStep(work, limit, active, host) {
  const others = active.map(workOf).filter(Boolean);
  const tooMany = active.length - limit + 1;
  const rows = others.map(other => {
    const park = button("Park", () => stateForm(other, "parked", host, tooMany > 1 ? null : {work, limit, active}));
    park.setAttribute("aria-label", "Park " + other.title);
    return el("li", "", el("span", "", other.title), el("span", "", stateSummary(other).text), park);
  });
  const verb = work.state === "parked" ? "resume" : "reopen";
  host.show(active.length + (active.length === 1 ? " work is" : " works are") + " active, and " + (tooMany > 1 ? "your limit is " + limit : "that is your limit"),
    [el("p", "", "To " + verb + " " + work.title + ", park " + (tooMany > 1 ? tooMany + " of them first." : active.length === 1 ? "this one." : "one of them.")), facts(rows, "works"),
      el("div", "choices", quietButton("Cancel", host.close))]);
}

function stateBox(id, cameFrom) {
  const box = el("dialog", "state");
  box.setAttribute("aria-labelledby", "state-title");
  box.addEventListener("close", () => {
    box.remove();
    const again = [...list.querySelectorAll("[data-key]")].find(node => node.dataset.key === cameFrom);
    (again || list.querySelector("h1"))?.focus({preventScroll: true});
  });
  const host = {
    turnTo(to) {
      const work = workOf(id);
      if (work) stateForm(work, to, host);
      else box.close();
    },
    close: () => box.close(),
    show(title, parts) {
      // Over the lock of a phone, this would show the work.
      if (isLocked()) return void lock.opened().then(() => host.show(title, parts));
      const head = el("h2", "", title);
      head.id = "state-title";
      head.tabIndex = -1;
      box.replaceChildren(head, ...parts.filter(Boolean));
      if (!box.open) {
        document.body.append(box);
        box.showModal();
      }
      head.focus();
    },
  };
  return host;
}

async function resume(work, node) {
  const active = works.works.filter(isOpen).map(other => other.id);
  const box = () => stateBox(work.id, "resume");
  if (works.max_active && active.length >= works.max_active) return limitStep(work, works.max_active, active, box());
  node.disabled = true;
  const answer = await changeState({work: work.id, from: work.state, to: "active"});
  node.disabled = false;
  if (answer.limit) {
    await refresh();
    return limitStep(work, answer.limit, answer.active, box());
  }
  toast(answer.problem ? capital(answer.problem) : work.title + " is active again.");
  drawWork();
}

// The buttons of the new state are where the old ones were, so a second press must not reach them.
async function drawWork() {
  shown.list = shown.body = null;
  await refresh();
  const acts = [...list.querySelectorAll(".acts")];
  for (const node of acts) node.inert = true;
  setTimeout(() => { for (const node of acts) node.inert = false; }, HOLD_MS);
}

function stateButton(work, to) {
  const node = button(STATES[to].verb, () => stateBox(work.id, to).turnTo(to));
  node.dataset.key = to;
  if (to === "dropped") node.className = "quiet";
  return node;
}

function about(work) {
  const ways = waysOut(work);
  if (!work.goal && !work.closing && !ways.length) return heading(work.title);
  const answers = (work.closing || []).flatMap(({question, answer}) => [el("dt", "", question), el("dd", "", answer)]);
  const node = el("details", "about", el("summary", "", heading(work.title), chevron()), work.goal ? el("p", "", work.goal) : null,
    answers.length ? el("dl", "closing", ...answers) : null, ways.length ? el("div", "acts", ...ways.map(to => stateButton(work, to))) : null);
  node.dataset.key = "about";
  return node;
}

function nextAct(work) {
  if (!canChangeState) return null;
  if (work.state !== "active") {
    const node = button(work.state === "parked" ? "Resume" : "Reopen", () => resume(work, node));
    node.dataset.key = "resume";
    return el("div", "acts now", node);
  }
  if (!isReady(work)) return null;
  const node = stateButton(work, "done");
  node.className = "primary";
  return el("div", "acts now", node);
}
