const OLD_DAYS = 30;
const PICTURE_HOSTS = ["private-user-images", "user-images", "camo"].map(name => name + ".githubusercontent.com");
const KEPT_TAGS = new Set(("p br hr b strong i em u s del ins sub sup kbd samp var code pre blockquote ul ol li dl dt dd "
  + "table thead tbody tfoot tr th td h2 h3 h4 h5 h6 details summary div span").split(" "));
const DROPPED_TAGS = new Set(("script style template iframe frame object embed noscript svg math form button select option textarea label "
  + "link meta base title audio canvas dialog slot head").split(" "));
const MARKS = {bad: ["✕", "red"], wait: ["○", ""], ok: ["✓", "green"], unknown: ["?", ""]};

const pulls = {list: null, listAt: 0, one: null, problem: "", isLoading: false, turn: 0};
const pullAddress = ({repository, number}) => "#/pulls/" + repository + "/" + number;
const pullsLink = () => document.querySelector(".rail>[data-place=pulls]");
const isOldPull = (pull, now = Date.now()) => now - Date.parse(pull.changed) > OLD_DAYS * 86400000;

function pullChanged(time) {
  const days = (Date.now() - Date.parse(time)) / 86400000;
  if (!Number.isFinite(days)) return "unknown";
  if (days > OLD_DAYS) return time.slice(0, 10);
  return days >= 1 && days < 2 ? "yesterday" : changedAgo(Date.parse(time) / 1000);
}

function changedNode(tag, className, time) {
  const node = el(tag, className, pullChanged(time));
  node.dataset.changed = time;
  return node;
}

function commandsAsCode(text) {
  return text.split("`").map((part, at) => at % 2 ? el("code", "", part) : part);
}

function webAddress(text) {
  try {
    const url = new URL(text, "https://github.com");
    return ["https:", "http:"].includes(url.protocol) ? url : null;
  } catch { return null; }
}

function cleanForeignNodes(source) {
  return [...source.childNodes].flatMap(node => node.nodeType === 3 ? [node.data] : node.nodeType === 1 ? cleanForeignElement(node) : []);
}

function cleanForeignElement(node) {
  const name = node.localName.toLowerCase();
  const attribute = key => node.getAttribute(key) || "";
  if (DROPPED_TAGS.has(name) || attribute("class").includes("js-render-enrichment-loader")) return [];
  if (name === "input") return attribute("type") === "checkbox" ? [node.getAttribute("checked") === null ? "☐" : "☑"] : [];
  if (name === "img") return [cleanForeignPicture(attribute("src"), attribute("alt"), attribute("class").split(" ").includes("emoji"))];
  if (name === "video") {
    const url = webAddress(attribute("src"));
    return url ? [outside(link("", url.href, "Open the video"))] : [];
  }
  const inside = cleanForeignNodes(node);
  if (name === "a") return cleanForeignLink(attribute("href"), inside);
  const tag = name === "h1" ? "h2" : name;
  if (!KEPT_TAGS.has(tag)) return inside;
  const made = el(tag, "", ...inside);
  for (const key of {td: ["colspan", "rowspan"], th: ["colspan", "rowspan"], ol: ["start"]}[tag] || []) {
    if (/^\d{1,4}$/.test(attribute(key))) made.setAttribute(key, attribute(key));
  }
  return [made];
}

const isPicture = node => node.className === "shot";

function cleanForeignLink(address, inside) {
  const url = address && !address.startsWith("#") ? webAddress(address) : null;
  if (!url || !inside.length) return inside;
  if (!inside.some(isPicture)) return [outside(link("", url.href, ...inside))];
  return PICTURE_HOSTS.includes(url.hostname) ? inside : [...inside, outside(link("", url.href, "Open " + url.hostname))];
}

function cleanForeignPicture(address, words, isEmoji) {
  if (isEmoji) return words;
  const url = webAddress(address);
  if (!url) return words;
  if (url.protocol !== "https:" || !PICTURE_HOSTS.includes(url.hostname)) return outside(link("", url.href, "Picture: " + (words || url.hostname)));
  const image = el("img");
  image.alt = words;
  image.src = url.href;
  const shot = button("", () => enlarge(image));
  shot.className = "shot";
  shot.setAttribute("aria-label", "Enlarge the picture" + (words ? " " + words : ""));
  shot.append(image);
  image.addEventListener("load", () => { if (image.naturalHeight <= 40) shot.classList.add("tiny"); });
  image.addEventListener("error", () => shot.replaceWith(el("span", "lost", "This picture did not load. ",
    againButton(false))));
  return shot;
}

function enlarge(image) {
  const box = el("dialog", "", image.cloneNode());
  box.id = "enlarged";
  box.setAttribute("aria-label", image.alt || "Picture");
  box.addEventListener("click", () => box.close());
  box.addEventListener("close", () => box.remove());
  document.body.append(box);
  box.showModal();
}

function cleanForeignHtml(html) {
  return cleanForeignNodes(new DOMParser().parseFromString(html, "text/html").body);
}

function pullRow(pull, isShared) {
  const {title, repository, number, head, base, state, bad, changed} = pull;
  const open = link("", pullAddress(pull), title);
  const tone = bad ? "red" : "";
  const row = el("tr", "", el("td", "", open, el("small", "", (isShared ? repository : folder(repository)) + " #" + number), el("small", "", head + " → " + base), el("small", ("slim " + tone).trim(), state)),
    el("td", ("state " + tone).trim(), state), changedNode("td", "end", changed));
  row.dataset.key = pullAddress(pull);
  row.addEventListener("click", event => { if (!event.target.closest("a") && !String(getSelection())) open.click(); });
  return row;
}

function pullTable(rows, all, hasHead) {
  const isShared = ({repository}) => all.some(other => other.repository !== repository && folder(other.repository) === folder(repository));
  const head = el("thead", hasHead ? "" : "unseen", el("tr", "", el("th", "", "Name"), el("th", "state", "State"), el("th", "end", "Changed")));
  return el("table", "prs", head, el("tbody", "", ...rows.map(pull => pullRow(pull, isShared(pull)))));
}

function listView({list, problem, isLoading}) {
  const top = el("div", "head", heading("Pull requests"), el("p", "", "Yours that are still open"));
  if (!list) return [top, problem ? problemPart(problem) : loadingPart()];
  const old = list.pulls.filter(pull => isOldPull(pull));
  const fresh = list.pulls.filter(pull => !old.includes(pull));
  const older = old.length ? el("details", "older", el("summary", "", chevron(), "Not changed for more than " + OLD_DAYS + " days", el("em", "", String(old.length))), pullTable(old, list.pulls, false)) : null;
  if (older) older.dataset.key = "older";
  const isComplete = list.left === 0 && !list.unread;
  const none = old.length ? "None of them changed in the last " + OLD_DAYS + " days." : isComplete ? "You have no open pull request. One that you open on GitHub is in this list the next time." : "";
  return [top, problem && !isLoading ? problemPart(problem, "This list is from " + changedAgo(pulls.listAt / 1000) + ". ") : null,
    fresh.length ? pullTable(fresh, list.pulls, true) : none ? el("p", "none", none) : null, older,
    list.left === null ? el("p", "hint", "GitHub did not say how many pull requests you have, so this list can miss some. ", againButton()) : null,
    list.left ? el("p", "hint", list.left + " more are only on ", outside(link("", "https://github.com/pulls", "GitHub")), ".") : null,
    list.unread ? el("p", "hint", "GitHub did not let your login read " + many(list.unread, "pull request") + ", so the list is not complete.") : null];
}

function againButton(goesUp = true) {
  const again = button(pulls.isLoading ? "Loading…" : "Try again", () => pullsLink() ? openPulls(goesUp) : location.reload());
  again.disabled = pulls.isLoading;
  return again;
}

const loadingPart = () => said("Loading from GitHub. This takes some seconds.");

function said(...words) {
  const node = el("p", "none", ...words);
  node.setAttribute("role", "status");
  return node;
}

function problemPart(problem, before = "") {
  return el("div", "problem", said(before, ...commandsAsCode(problem)), againButton());
}

function oneView(address, {one, list, problem}) {
  const back = link("back always", "#/pulls", "‹ Pull requests");
  const known = one || list?.pulls.find(pull => pullAddress(pull) === "#/pulls/" + address);
  if (!one) return [back, el("div", "head", heading(known?.title || "Pull request"), el("p", "", address.replace(/\/(?=[^/]*$)/, " #"))), problem ? problemPart(problem) : loadingPart()];
  const facts = el("p", "", el("b", "", one.state), " · " + folder(one.repository) + " #" + one.number + " · " + one.head + " → " + one.base + " · changed ", changedNode("span", "", one.changed));
  const files = Number.isInteger(one.files) ? " · " + many(one.files, "file") : "";
  const text = cleanForeignHtml(one.html);
  return [back, el("div", "head", heading(one.title), facts),
    el("div", "acts", link("open", BASE + "pulls/code#" + address, "See the code" + files), outside(link("open still", one.url, "Open on GitHub"))),
    problem ? problemPart(problem, "This is what GitHub said before. ") : null,
    mergeCard(one.merge),
    el("section", "card text", ...(text.length ? text : [el("p", "", "It has no description.")])),
    one.left ? el("p", "hint", many(one.left, "earlier comment") + " " + (one.left === 1 ? "is" : "are") + " only on ", outside(link("", one.url, "GitHub")), ".") : null,
    one.conversationIsComplete ? null : el("p", "hint", "GitHub did not send all the comments. Read them on ", outside(link("", one.url, "GitHub")), "."),
    ...one.conversation.map(entry => saidCard(entry, one)),
    one.conversationIsComplete && !one.conversation.length ? el("p", "count", "No comments yet.") : null];
}

function mergeCard({title, lines, again}) {
  return el("section", "card merge", el("h2", "", title), ...lines.map(mergeLine), again ? againButton(false) : null);
}

function mergeLine({mark, name, text, url, names}) {
  const [sign, tone] = MARKS[mark] || MARKS.unknown;
  const parts = [el("i", tone, sign), el("span", "", name ? el("b", "", name) : null, name ? " " : "", text)];
  if (names) {
    const node = el("details", "", el("summary", "line", ...parts, chevron()), el("ul", "names", ...names.map(name => el("li", "", name))));
    node.dataset.key = "names " + mark;
    return node;
  }
  const log = url && webAddress(url);
  return el("div", "line", ...parts, log ? outside(link("log", log.href, "See the log")) : null);
}

function saidCard({author, did, at, html, notes = [], left}, {url}) {
  return el("section", "card text", el("p", "who", el("b", "", author), " " + did + " · ", at ? changedNode("span", "", at) : "time unknown"), ...cleanForeignHtml(html),
    ...notes.map(note => el("div", "note", el("code", "", note.place), ...cleanForeignHtml(note.html))),
    left ? el("p", "who", many(left, "more note") + (left === 1 ? " is" : " are") + " only on ", outside(link("", url, "GitHub")), ".") : null);
}

function drawPulls(isNew) {
  const {pull} = route();
  const parts = pull ? oneView(pull, pulls) : listView(pulls);
  draw(app, parts, isNew);
  finish(isNew);
}

async function openPulls(isNew = false) {
  const {pull} = route();
  const mine = ++pulls.turn;
  if (pulls.one?.address !== pull) pulls.one = null;
  Object.assign(pulls, {problem: "", isLoading: true});
  drawPulls(isNew);
  const answer = await ask("pulls" + (pull ? "/" + pull.split("/").map(encodeURIComponent).join("/") : "")).catch(() => null);
  if (mine !== pulls.turn) return;
  pulls.isLoading = false;
  const data = answer && JSON.parse(answer.body);
  if (answer?.status !== 200) pulls.problem = data?.error || "The senpai service did not answer. " + (PHONE ? "Your computer can be asleep or off." : "Run `senpai open`, then try again.");
  else if (pull) pulls.one = {...data, address: pull};
  else {
    Object.assign(pulls, {list: data, listAt: Date.now()});
    const menuEntry = pullsLink();
    if (menuEntry) showNumber(menuEntry, data.pulls.filter(entry => !isOldPull(entry)).length);
  }
  if (route().place === "pulls" && route().pull === pull) drawPulls(false);
}

function showPulls(hash, moved) {
  shown = {key: hash, pick: hash};
  if (moved) return openPulls(true);
  for (const node of app.querySelectorAll("[data-changed]")) node.textContent = pullChanged(node.dataset.changed);
  finish(false);
}

document.addEventListener("click", event => {
  if (location.hash === "#/pulls" && event.target.closest?.(".rail>[data-place=pulls],.tabs>[data-place=pulls]")) openPulls();
});
