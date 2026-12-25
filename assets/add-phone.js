const CARD_MINUTES = 10;
const POWER = "It can read all your work, and decide with Face ID.";
const newPhone = {stage: "", drawn: "", changed: 0, opened: 0, phones: 0, isSent: false, problem: "", names: {}, setup: {}, port: null};
const TURN_ON_MS = 60000;

const isTurningOn = () => newPhone.stage === "turning";
const isAddingPhone = () => newPhone.stage === "wait" || isTurningOn();

const cardKey = card => (card?.asks || []).map(ask => ask.id).join(" ");

// The card of the service can end without a click here.
function followCard(data, moved) {
  if (moved) newPhone.problem = "";
  if (moved && ["ended", "setup"].includes(newPhone.stage)) newPhone.stage = "";
  if (data.card) {
    if (newPhone.stage !== "wait") newPhone.opened = Date.now();
    newPhone.stage = "wait";
  } else if (newPhone.stage === "wait") {
    newPhone.stage = data.phones.length > newPhone.phones ? "" : "ended";
  }
  if (isTurningOn() && data.setup?.done) setTimeout(openCard);
  if (isTurningOn() && data.setup?.error) Object.assign(newPhone, {stage: "setup", setup: {trouble: "other", text: data.setup.error}});
  newPhone.phones = data.phones.length;
  const drawn = newPhone.stage + " " + cardKey(data.card);
  if (drawn !== newPhone.drawn) Object.assign(newPhone, {drawn, changed: Date.now(), problem: ""});
}

// A redraw would take the cursor out of the name that the person types.
function isNamingPhone({status, body}) {
  return Boolean(document.activeElement?.closest?.(".adding label")) && status === 200 && newPhone.drawn === "wait " + cardKey(JSON.parse(body).card);
}

function holdNewCard() {
  if (Date.now() - newPhone.changed < HOLD_MS) hold(".adding .choices");
}

async function clickCard(action, body = {}) {
  if (newPhone.isSent) return false;
  Object.assign(newPhone, {isSent: true, problem: ""});
  drawPhones();
  const {problem, setup} = await send("phones/" + action, body);
  newPhone.isSent = false;
  if (setup) Object.assign(newPhone, {stage: "setup", setup, changed: Date.now()});
  if (!problem && action === "turn-on") startTurningOn();
  if (!problem && ["allow", "cancel"].includes(action)) {
    newPhone.stage = "";
    phonesAnswer.body = JSON.stringify({...JSON.parse(phonesAnswer.body), card: null});
  }
  drawnPhones = "";
  await refresh();
  if (problem) newPhone.problem = capital(problem);
  if (route().place !== "phones") return !problem;
  drawPhones();
  (app.querySelector(".adding h2") || app.querySelector("h1"))?.focus({preventScroll: true});
  return !problem;
}

const openCard = (port = newPhone.port) => {
  newPhone.port = port;
  return clickCard("open", {port});
};

// While the service restarts, no answer comes that could end this.
function startTurningOn() {
  newPhone.stage = "turning";
  const started = newPhone.started = Date.now();
  setTimeout(() => {
    if (!isTurningOn() || newPhone.started !== started) return;
    newPhone.stage = "";
    if (route().place !== "phones") return;
    Object.assign(newPhone, {stage: "setup", setup: {trouble: "other", text: "The setup did not finish. Run senpai phone add in a terminal to see why."}});
    drawPhones();
  }, TURN_ON_MS);
}

async function allowPhone(ask, name) {
  if (await clickCard("allow", {id: ask.id, name})) toast(name + " can open senpai.");
}

function cardButton(key, text, press, className = "") {
  const node = button(text, press);
  node.className = className;
  node.dataset.key = "adding " + key;
  node.disabled = newPhone.isSent;
  return node;
}

const tile = (className, content) => el("div", "tile " + className, content);
const cardTitle = text => {
  const node = el("h2", "", text);
  node.tabIndex = -1;
  return node;
};
const closeButton = () => cardButton("close", "Cancel", () => {
  newPhone.stage = "";
  drawPhones();
});
const cancelCardButton = () => cardButton("cancel", "Cancel", () => clickCard("cancel"));

function say(title, ...parts) {
  const problem = newPhone.problem ? el("p", "red", newPhone.problem) : null;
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
    say(grid ? "Point the camera of your phone at this" : "Open this address on your phone", address, onlineLine(data.card.online), [cancelCardButton()]));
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
  name.value = newPhone.names[ask.id] ?? suggestedName(ask, phones);
  name.maxLength = 60;
  name.autocomplete = "off";
  name.dataset.key = "adding name";
  name.addEventListener("input", () => { newPhone.names[ask.id] = name.value; });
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
  const problem = newPhone.problem ? el("p", "red", newPhone.problem) : null;
  problem?.setAttribute("role", "alert");
  return el("section", "card adding", el("div", "askers", cardTitle("Which number does your phone show?"), el("p", "", POWER), problem, ...asks.map(row)));
}

function endedCard() {
  const isOld = Date.now() - newPhone.opened >= CARD_MINUTES * 60000;
  return el("section", "card adding short", say(isOld ? "No phone came in " + CARD_MINUTES + " minutes" : "senpai stopped waiting",
    [cardButton("open", "Wait again", () => openCard(), "primary"), closeButton()]));
}

const NOT_READY = {
  missing: () => ["This computer has no Tailscale", "Your phone reaches senpai through Tailscale, your own private network.", openLink("https://tailscale.com/download", "Get Tailscale")],
  off: () => ["Tailscale is off on this computer", "Turn it on in the Tailscale app."],
  certificates: () => ["Your Tailscale network has no HTTPS yet", "Turn on HTTPS Certificates at the end of its DNS page.", openLink("https://login.tailscale.com/admin/dns", "Open the DNS page")],
  busy: ({count}) => [count === 1 ? "1 thing waits for you" : count + " things wait for you", "The setup restarts senpai. Decide " + (count === 1 ? "this" : "these") + " first.", link("open", "#", "For you")],
  port: ({port, free}) => [port === 443 ? "Another page has the usual port, 443" : "Another page has port " + port, "senpai leaves it alone" + (free ? " and can use port " + free + "." : "."),
    free && cardButton("port", "Use port " + free, () => openCard(free), "primary")],
  other: ({text}) => ["senpai cannot give your phone an address", text.startsWith("tailscale ") ? text : capital(text)],
};
const openLink = (to, text) => outside(link("open", to, text));

function setupCard() {
  const {setup} = newPhone;
  if (setup.state) {
    const host = setup.address.slice("https://".length, -1);
    return el("section", "card adding short", say("Give senpai an address for your phone", el("p", "", el("b", "", host)),
      el("p", "", "Only devices in your Tailscale network can open it. The name goes into a public list of certificates and stays there."),
      [cardButton("turn-on", "Turn on", () => clickCard("turn-on", {port: newPhone.port}), "primary"), closeButton()]));
  }
  const [title, text, action] = NOT_READY[setup.trouble](setup);
  const again = setup.trouble === "port" && setup.free ? null : cardButton("again", "Check again", () => openCard(), action ? "" : "primary");
  return el("section", "card adding short", say(title, el("p", "", text), [action || null, again, closeButton()]));
}

const turningCard = () => el("section", "card adding short", say("Turning on…", el("p", "", "This takes a few seconds."), []));

function addPhoneButton() {
  if (newPhone.stage) return null;
  return cardButton("open", "Add a phone", () => {
    Object.assign(disconnecting, {name: "", failed: "", problem: ""});
    openCard(null);
  }, "primary");
}

function addPhoneCard(data) {
  if (data.card?.asks.length === 1) return askCard(data.card.asks[0], data.phones);
  if (data.card?.asks.length) return askersCard(data.card.asks, data.phones);
  if (data.card) return qrCard(data);
  const card = {ended: endedCard, setup: setupCard, turning: turningCard}[newPhone.stage];
  if (card) return card();
  return newPhone.problem ? el("p", "notice offline", newPhone.problem) : null;
}
