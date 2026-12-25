const CARD_MINUTES = 10;
const POWER = "It can read all your work, and decide with Face ID.";
const adding = {stage: "", drawn: "", changed: 0, opened: 0, phones: 0, isSent: false, problem: "", names: {}};

const isAddingPhone = () => adding.stage === "wait";

const cardKey = card => (card?.asks || []).map(ask => ask.id).join(" ");

// The card of the service can end without a click here.
function followCard(data, moved) {
  if (moved) adding.problem = "";
  if (moved && adding.stage === "ended") adding.stage = "";
  if (data.card) {
    if (adding.stage !== "wait") adding.opened = Date.now();
    adding.stage = "wait";
  } else if (adding.stage === "wait") {
    adding.stage = data.phones.length > adding.phones ? "" : "ended";
  }
  adding.phones = data.phones.length;
  const drawn = adding.stage + " " + cardKey(data.card);
  if (drawn !== adding.drawn) Object.assign(adding, {drawn, changed: Date.now(), problem: ""});
}

// A redraw would take the cursor out of the name that the person types.
function isNamingPhone({status, body}) {
  return Boolean(document.activeElement?.closest?.(".adding label")) && status === 200 && adding.drawn === "wait " + cardKey(JSON.parse(body).card);
}

function holdNewCard() {
  if (Date.now() - adding.changed < HOLD_MS) hold(".adding .choices");
}

async function clickCard(action, body = {}) {
  if (adding.isSent) return false;
  Object.assign(adding, {isSent: true, problem: ""});
  drawPhones();
  const {problem} = await send("phones/" + action, body);
  adding.isSent = false;
  if (!problem && ["allow", "cancel"].includes(action)) {
    adding.stage = "";
    phonesAnswer.body = JSON.stringify({...JSON.parse(phonesAnswer.body), card: null});
  }
  drawnPhones = "";
  await refresh();
  if (problem) adding.problem = capital(problem);
  if (route().place !== "phones") return !problem;
  drawPhones();
  (app.querySelector(".adding h2") || app.querySelector("h1"))?.focus({preventScroll: true});
  return !problem;
}

async function allowPhone(ask, name) {
  if (await clickCard("allow", {id: ask.id, name})) toast(name + " can open senpai.");
}

function cardButton(key, text, press, className = "") {
  const node = button(text, press);
  node.className = className;
  node.dataset.key = "adding " + key;
  node.disabled = adding.isSent;
  return node;
}

const tile = (className, content) => el("div", "tile " + className, content);
const cardTitle = text => {
  const node = el("h2", "", text);
  node.tabIndex = -1;
  return node;
};
const cancelButton = () => cardButton("cancel", "Cancel", () => clickCard("cancel"));

function say(title, ...parts) {
  const problem = adding.problem ? el("p", "red", adding.problem) : null;
  problem?.setAttribute("role", "alert");
  const choices = parts.pop();
  return el("div", "say", cardTitle(title), ...parts, problem, el("div", "choices", ...choices));
}

function qrPicture(grid) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  const path = document.createElementNS(svg.namespaceURI, "path");
  path.setAttribute("d", grid.flatMap((row, y) => row.map((isDark, x) => isDark ? "M" + x + " " + y + "h1v1h-1z" : "")).join(""));
  path.setAttribute("fill", "currentColor");
  svg.setAttribute("viewBox", "0 0 " + grid.length + " " + grid.length);
  svg.setAttribute("role", "img");
  svg.setAttribute("aria-label", "QR code with the address");
  svg.append(path);
  return svg;
}

function onlineLine(online) {
  if (!online) return null;
  if (!online.length) return el("p", "state red", "No phone is online in Tailscale. Turn Tailscale on, on your phone.");
  const who = online.length > 2 ? online.length + " phones" : listed(online);
  return el("p", "state", who + (online.length > 1 ? " are" : " is") + " online in Tailscale");
}

function qrCard(data) {
  const grid = qrCode(data.address);
  const address = el("p", "address", grid ? "Or open" : "Open", el("code", "", data.address.slice("https://".length, -1)), "in Safari", button("Copy", () => copyText(data.address, "Address")));
  return el("section", "card adding", grid ? tile("code", qrPicture(grid)) : null,
    say(grid ? "Point the camera of your phone at this" : "Open this address on your phone", address, onlineLine(data.card.online), [cancelButton()]));
}

function suggestedName({device}, phones) {
  const name = device.model || (device.kind === "iPhone or iPad" ? "iPad" : device.kind) || "Phone";
  const isFree = name => !phones.some(phone => phone.name === name);
  for (let number = 1; ; number++) {
    const next = number === 1 ? name : name + " " + number;
    if (isFree(next)) return next;
  }
}

function aboutPhone({device, login, own}) {
  const name = el("b", "", device.model || device.kind || "Device not known");
  const facts = [device.name, own ? "your Tailscale account" : own === null ? login : ""].filter(Boolean);
  return [el("p", "", name, ...facts.map(fact => " · " + fact)), own === false ? el("p", "red", "Another Tailscale account: " + login) : null];
}

function askCard(ask, phones) {
  const name = el("input");
  name.value = adding.names[ask.id] ?? suggestedName(ask, phones);
  name.maxLength = 60;
  name.autocomplete = "off";
  name.dataset.key = "adding name";
  name.addEventListener("input", () => { adding.names[ask.id] = name.value; });
  return el("section", "card adding", tile("pair", String(ask.number)),
    say("Does your phone show " + ask.number + "?", ...aboutPhone(ask), el("p", "", POWER), el("label", "", "Name", name),
      [cardButton("allow", "Allow", () => allowPhone(ask, name.value.trim()), "primary"), cardButton("refuse", "Refuse", () => clickCard("refuse", {id: ask.id}))]));
}

function askersCard(asks, phones) {
  const row = ask => {
    const buttons = ["Allow", "Refuse"].map((text, at) => {
      const node = cardButton(text + " " + ask.id, text, () => at ? clickCard("refuse", {id: ask.id}) : allowPhone(ask, suggestedName(ask, phones)));
      node.setAttribute("aria-label", text + " " + ask.number);
      return node;
    });
    return el("div", "asker", tile("pair", String(ask.number)), el("div", "about", ...aboutPhone(ask)), el("div", "choices", ...buttons));
  };
  const problem = adding.problem ? el("p", "red", adding.problem) : null;
  problem?.setAttribute("role", "alert");
  return el("section", "card adding", el("div", "askers", cardTitle("Which number does your phone show?"), el("p", "", POWER), problem, ...asks.map(row)));
}

function endedCard() {
  const isOld = Date.now() - adding.opened >= CARD_MINUTES * 60000;
  return el("section", "card adding short", say(isOld ? "No phone came in " + CARD_MINUTES + " minutes" : "senpai stopped waiting",
    [cardButton("open", "Wait again", () => clickCard("open"), "primary"), cardButton("close", "Cancel", () => { adding.stage = ""; drawPhones(); })]));
}

function addPhoneButton() {
  if (adding.stage) return null;
  return cardButton("open", "Add a phone", () => {
    Object.assign(disconnecting, {name: "", failed: "", problem: ""});
    clickCard("open");
  }, "primary");
}

function addPhoneCard(data) {
  if (data.card?.asks.length === 1) return askCard(data.card.asks[0], data.phones);
  if (data.card?.asks.length) return askersCard(data.card.asks, data.phones);
  if (data.card) return qrCard(data);
  if (adding.stage === "ended") return endedCard();
  return adding.problem ? el("p", "notice offline", adding.problem) : null;
}
