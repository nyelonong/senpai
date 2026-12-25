const lock = (() => {
  const AWAY_MS = 5 * 60 * 1000;
  const REPORT_MS = 30 * 1000;
  // A browser can refuse a question that no tap started, and it does so at once.
  const REFUSED_AT_ONCE_MS = 1000;
  const UNLOCK = "/phone/unlock";
  const NOT_YOU = "Your phone did not confirm that it is you.";
  const NO_ANSWER = "Your computer does not answer. Check that it is awake.";
  const [box, problem, button, again] = ["lock", "lock-problem", "unlock", "add-again"].map(id => document.getElementById(id));
  const readers = [];
  const waiting = new Map();
  let state = "covered";
  let key = saved("senpai-unlocked");
  let asking = null;
  let wasAskingWhenLeft = false;
  let leftAt = 0;
  let hasStorage = true;
  let hiddenTitle = null;

  function saved(name) {
    try { return sessionStorage.getItem(name); } catch { return null; }
  }

  function save(name, value) {
    try { value === null ? sessionStorage.removeItem(name) : sessionStorage.setItem(name, value); } catch { hasStorage = false; }
  }

  const isShut = () => state !== "open";
  const header = () => key ? {"Senpai-Unlocked": key} : {};

  function change(next) {
    state = next;
    box.classList.toggle("covers", state === "covered");
    document.documentElement.toggleAttribute("data-shut", isShut());
    if (isShut() && !box.open) {
      hiddenTitle = document.title;
      document.title = "senpai";
      box.showModal();
    }
    if (!isShut()) leftAt = 0;
    if (!isShut() && box.open) {
      document.title = hiddenTitle;
      box.close();
      for (const go of readers.splice(0)) go();
    }
  }

  function tell(text, label = "Unlock", canAdd = false) {
    problem.textContent = text;
    button.textContent = label;
    button.classList.toggle("asking", Boolean(asking));
    again.hidden = !canAdd;
  }

  function shut() {
    key = null;
    save("senpai-unlocked", null);
    asking = null;
    change("locked");
    tell("");
    askWithoutTap();
  }

  function open(newKey) {
    key = newKey;
    save("senpai-unlocked", key);
    save("senpai-left", document.hidden ? Date.now() : null);
    asking = null;
    change(document.hidden ? "covered" : "open");
  }

  // WebKit refuses the question while the page has no focus.
  function askWithoutTap() {
    if (document.hidden || state !== "locked" || asking) return;
    if (document.hasFocus()) unlock(true);
    else addEventListener("focus", askWithoutTap, {once: true});
  }

  async function askForKey() {
    const proof = await sign(UNLOCK, "", true);
    const answer = await fetch(UNLOCK, {method: "POST", cache: "no-store", headers: {"Senpai-Passkey": proof}}).catch(() => {
      throw new NotSent(NO_ANSWER, 0);
    });
    const said = await answer.json().catch(() => ({}));
    if (!said.key) throw new NotSent(said.error, answer.status);
    return said.key;
  }

  async function unlock(isAutomatic) {
    const mine = asking = {};
    const began = Date.now();
    tell("", "Waiting for your phone…");
    let status;
    try {
      return open(await askForKey());
    } catch (failure) {
      if (!(failure instanceof NotSent)) throw failure;
      status = failure.status;
    }
    if (asking !== mine) return;
    asking = null;
    if (status === 401) return location.reload();
    const isOther = status !== undefined && status !== 403;
    if (isOther) tell(status ? "Your computer has a problem. Try again." : NO_ANSWER, "Try again");
    else if (isAutomatic && Date.now() - began < REFUSED_AT_ONCE_MS) tell("");
    else tell(NOT_YOU, "Unlock", true);
  }

  function leave() {
    wasAskingWhenLeft = Boolean(asking);
    leftAt = Date.now();
    if (isShut()) return;
    save("senpai-left", Date.now());
    change("covered");
  }

  function comeBack() {
    if (document.hidden) return;
    // The question can hide the page itself, and a person who cancels it must not get it again at once.
    const isAfterQuestion = wasAskingWhenLeft && Date.now() - leftAt < AWAY_MS;
    if (state === "locked") return isAfterQuestion || askWithoutTap();
    if (hasStorage) key = saved("senpai-unlocked");
    const left = Number(saved("senpai-left")) || leftAt || Date.now();
    const away = Date.now() - left;
    save("senpai-left", null);
    if (!key || away < 0 || away >= AWAY_MS) return shut();
    change("open");
    report();
  }

  async function report() {
    if (isShut() || document.hidden) return;
    const sent = key;
    const answer = await fetch("/phone/in-front", {method: "POST", cache: "no-store", headers: header()}).catch(() => null);
    if (answer?.status === 401) location.reload();
    if (answer?.status === 423 && sent === key) shut();
  }

  const opened = () => new Promise(go => isShut() ? readers.push(go) : go());

  async function read(url, limit, until) {
    if (isShut()) return (await readWhenOpen(url, limit, until)).clone();
    const sent = key;
    const signal = limit ? AbortSignal.timeout(limit) : until;
    const answer = await fetch(url, {cache: "no-store", headers: header(), signal});
    if (answer.status === 401) location.reload();
    if (answer.status !== 423) return answer;
    if (sent === key) shut();
    return read(url, limit, until);
  }

  function readWhenOpen(url, limit, until) {
    if (!waiting.has(url)) waiting.set(url, opened().then(() => {
      waiting.delete(url);
      return read(url, limit, until);
    }));
    return waiting.get(url);
  }

  button.addEventListener("click", () => unlock(false));
  again.addEventListener("click", () => { again.hash = location.hash; });
  box.addEventListener("cancel", event => event.preventDefault());
  box.addEventListener("close", () => { if (isShut()) box.showModal(); });
  document.addEventListener("visibilitychange", () => document.hidden ? leave() : comeBack());
  addEventListener("pageshow", event => { if (event.persisted) comeBack(); });
  setInterval(report, REPORT_MS);
  if (document.hidden) change("covered");
  else comeBack();
  return {isShut, shut, header, read, opened};
})();
