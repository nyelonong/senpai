const isDone = task => task.group === "done";
const isAsking = agent => agent.state === "asking";
const minutesSince = time => Math.max(0, Math.floor((Date.now() - new Date(time)) / 60000));
const isOpen = work => !work.error && !work.over && work.state === "active";
const places = {"": "you", "/item": "you", "/you": "you", "/works": "works", "/running": "running", "/documents": "documents", "/folders": "documents", "/phones": "phones", "/pulls": "pulls", "/jump": "jump"};

function decoded(text) {
  try { return decodeURIComponent(text); } catch { return text; }
}

function pageRoute(hash) {
  const [text, heading] = hash.replace(/^#/, "").split("#");
  if (!text.startsWith("/")) {
    const [work, task, file] = text.split("/");
    if (file) return {place: "work", work, task, file: decoded(file)};
    return work ? {place: "work", work, task} : {place: "you"};
  }
  const [, name, first, second] = text.split("/");
  const place = places["/" + name] || "you";
  const document = text.split("/").slice(2).filter(Boolean).map(name => "/" + decoded(name)).join("");
  if (name === "folders") return {place, folders: true};
  if (place === "documents" && document) return heading ? {place, document, heading: decoded(heading)} : {place, document};
  const pull = text.split("/").slice(2);
  if (name === "pulls" && pull.length === 3) return {place, pull: pull.map(decoded).join("/")};
  if (name === "item") return {place, item: first};
  return name === "you" && second ? {place, work: first, task: second} : {place};
}

const kindNames = {diff: "Diff review", document: "Document review", question: "Question"};
const folder = path => path.split("/").filter(Boolean).pop() || path;

function placeText(item, items) {
  if (item.kind === "question") return item.places.map(place => place.startsWith("/") ? folder(place) : place).join(" · ");
  const others = items.filter(other => other.kind !== "question").flatMap(other => other.places);
  const isShared = path => others.some(other => other !== path && folder(other) === folder(path));
  return item.places.map(path => isShared(path) ? path : folder(path)).join(" · ");
}

function itemRow(item, items) {
  return {pick: "#/item/" + item.id, item, title: item.title || "(no description)", minutes: Math.floor(item.age / 60),
    sub: [kindNames[item.kind] || item.kind, placeText(item, items)].filter(Boolean).join(" · ")};
}

function askingRow(agent, start = "#/you/") {
  const to = agent.work ? start + agent.work.id + "/" + agent.task?.id : "";
  return {pick: agent.task ? to : agent.work ? "#" + agent.work.id : "", agent, title: agent.task?.name || agent.work?.title || "No task yet",
    minutes: agent.minutes, sub: "Needs you · " + agent.project + " · " + agent.agent};
}

function taskNote(task) {
  let first = "";
  if (task.group === "people") first = task.waits;
  if (task.after) first = "After task " + task.after.id + (task.after.name ? ", " + task.after.name : "") + (task.after.done ? " (done)" : "");
  return [first, task.note].filter(Boolean).join(": ");
}

function taskRow(work, task, start = "#") {
  return {pick: start + work.id + "/" + task.id, task, title: task.name, minutes: task.updated ? minutesSince(task.updated) : null, sub: taskNote(task) || task.next || ""};
}

function forYou(data) {
  const now = [...data.items.map(item => itemRow(item, data.items)), ...data.agents.filter(isAsking).map(agent => askingRow(agent))];
  const works = data.works.filter(isOpen).map(work => ({title: work.title, work: work.id,
    rows: work.tasks.filter(task => task.group === "you").map(task => taskRow(work, task, "#/you/"))}));
  const dated = works.flatMap(group => group.rows.filter(row => row.task.due)).sort((a, b) => a.task.due < b.task.due ? -1 : 1);
  const undated = works.map(group => ({...group, rows: group.rows.filter(row => !row.task.due)}));
  return [{title: "With a deadline", rows: dated}, {title: "An agent is waiting now", rows: now}, ...undated].filter(group => group.rows.length);
}

const waitingCount = data => forYou(data).reduce((sum, group) => sum + group.rows.length, 0);

function jumpHits(data, words, inSketches = [], hasDocuments = false, hasPulls = false) {
  const wanted = words.trim().toLowerCase();
  const has = text => (text || "").toLowerCase().includes(wanted);
  const works = data.works.filter(work => !work.error);
  const tasks = works.flatMap(work => work.tasks.map(task => ({to: "#" + work.id + "/" + task.id, title: task.name || "Task " + task.id,
    sub: work.title + " · Task " + task.id, more: [task.note, task.next].join("\n")})));
  const all = [
    ...data.items.map(item => itemRow(item, data.items)).map(row => ({to: row.pick, title: row.title, sub: row.sub})),
    {to: "#", title: "For you", sub: "What waits for you"}, {to: "#/running", title: "Running", sub: "Programs on this computer"},
    ...(hasDocuments ? [{to: "#/documents", title: "Documents", sub: "The last changed first"}] : []),
    ...(hasPulls ? [{to: "#/pulls", title: "Pull requests", sub: "Yours that are still open"}] : []),
    ...(data.phones ? [{to: "#/phones", title: "Phones", sub: "What can open senpai"}] : []),
    ...works.map(work => ({to: "#" + work.id, title: work.title, sub: "Work", more: work.goal})), ...tasks,
  ];
  const named = all.filter(hit => has(hit.title));
  const sketches = new Set(inSketches.map(({work, task}) => "#" + work + "/" + task));
  const inText = wanted.length < 3 ? [] : all.filter(hit => !named.includes(hit) && (has(hit.more) || sketches.has(hit.to)));
  return [...named, ...inText.map(hit => ({...hit, sub: hit.sub + " · in the text"}))].slice(0, 8);
}

const NAME_CHARS = 45;
const headOf = name => name.length > NAME_CHARS ? name.match(/^(.{4,60}?)(?:: | \()/)?.[1] : undefined;

function shortName(name, names) {
  const head = headOf(name);
  const hasTwoWords = Boolean(head?.includes(" "));
  const isSharedHead = () => names.filter(other => other === head || headOf(other) === head).length > 1;
  return hasTwoWords && !isSharedHead() ? head : name;
}

// Storage belongs to one address with its port; a cookie goes to every port.
function keyHeader() {
  try {
    const key = localStorage.getItem("senpai-key");
    return key ? {"X-Senpai-Key": key} : {};
  } catch { return {}; }
}

const readData = url => readFrom(url, {headers: keyHeader()});

const ICONS = {folder: "M4 6h6l2 2h8v11H4z", you: "M4 13h4l2 3h4l2-3h4M4 13l3-8h10l3 8v6H4z", works: "M4 6h16M4 12h16M4 18h10", running: "M4 13h4l2-7 4 13 2-6h4",
  documents: "M7 3h7l4 4v14H7zM14 3v4h4M10 12h5M10 16h5",
  pulls: "M9.400 6A2.400 2.400 0 114.600 6 2.400 2.400 0 019.400 6zM9.400 18a2.400 2.400 0 11-4.800 0 2.400 2.400 0 014.800 0zM19.400 18a2.400 2.400 0 11-4.800 0 2.400 2.400 0 014.800 0zM7 8.400v7.200M17 15.600V10a4 4 0 00-4-4h-1.500M13.500 3.500L11 6l2.500 2.500",
  jump: "M11 5a6 6 0 100 12 6 6 0 000-12zM20 20l-4.500-4.500", clear: "M7 7l10 10M17 7L7 17",
  phones: "M8 3h8a1.500 1.500 0 011.500 1.500v15A1.500 1.500 0 0116 21H8a1.500 1.500 0 01-1.500-1.500v-15A1.500 1.500 0 018 3zM11 17.500h2"};

function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  const path = document.createElementNS(svg.namespaceURI, "path");
  path.setAttribute("d", ICONS[name]);
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", "icon");
  svg.setAttribute("aria-hidden", "true");
  svg.append(path);
  return svg;
}

function railLink(href, text, isCurrent) {
  const link = document.createElement("a");
  link.href = href;
  link.append(Object.assign(document.createElement("span"), {textContent: text}));
  if (isCurrent) link.setAttribute("aria-current", "page");
  return link;
}

function showNumber(link, number, isHot) {
  link.querySelector("small")?.remove();
  if (!number) return;
  link.append(Object.assign(document.createElement("small"), {textContent: number, className: isHot ? "hot" : ""}));
}

const SEEN_PHONES = "senpai-seen-phones";
const phoneKey = phone => JSON.stringify([phone.name, phone.added]);

function seenPhones() {
  try {
    const kept = JSON.parse(localStorage.getItem(SEEN_PHONES));
    return Array.isArray(kept) ? kept : [];
  } catch { return []; }
}

function seePhones(phones, marked) {
  const seen = new Set(seenPhones().map(pair => JSON.stringify(pair)));
  for (const phone of phones) if (!seen.has(phoneKey(phone))) marked.add(phoneKey(phone));
  if (document.visibilityState !== "visible") return;
  try { localStorage.setItem(SEEN_PHONES, JSON.stringify(phones.map(phone => [phone.name, phone.added]))); } catch {}
}

function showPhonesLink(link, phones) {
  link.hidden = !phones;
  if (!phones) return;
  const seenTimes = new Set(seenPhones().map(pair => pair?.[1]));
  const fresh = (phones.added || []).filter(added => !seenTimes.has(added)).length;
  showNumber(link, phones.damaged ? "Cannot be read" : fresh ? fresh + " new" : phones.added.length, phones.damaged || fresh > 0);
}

function showRail(data, base, route) {
  const railLinks = [...document.querySelectorAll(".rail>[data-place]")];
  for (const link of railLinks) {
    if (route.place === link.dataset.place) link.setAttribute("aria-current", "page");
    else link.removeAttribute("aria-current");
  }
  if (!data) return;
  showNumber(railLinks.find(link => link.dataset.place === "you"), waitingCount(data), true);
  showPhonesLink(railLinks.find(link => link.dataset.place === "phones"), data.phones);
  if ("documents" in data) railLinks.find(link => link.dataset.place === "documents").hidden = !data.documents;
  const heading = (text, to) => {
    const title = document.createElement("h2");
    title.append(to ? railLink(to, text, route.place === "works") : text);
    return title;
  };
  const workLink = work => {
    const link = railLink(base + "#" + work.id, work.title || work.id, route.place === "work" && route.work === work.id);
    const mine = work.error ? 0 : work.tasks.filter(task => task.group === "you").length;
    if (work.error) showNumber(link, "Cannot be read", true);
    else if (isOpen(work)) showNumber(link, mine || work.tasks.filter(isDone).length + "/" + work.tasks.length, mine > 0);
    return link;
  };
  const open = data.works.filter(work => work.error || isOpen(work));
  const parked = data.works.filter(work => !work.error && !work.over && work.state === "parked");
  const unread = railLink(base + "#/works", "Works");
  showNumber(unread, "Cannot be read", true);
  const first = data.works.length ? [heading("Works", base + "#/works")] : data.error ? [unread] : [];
  document.getElementById("rail-works").replaceChildren(...first, ...open.map(workLink),
    ...(parked.length ? [heading("Parked")] : []), ...parked.map(workLink));
}

if (typeof module !== "undefined" && module.exports) module.exports = {pageRoute, forYou, jumpHits, shortName};
