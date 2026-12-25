const FOLDERS = "#/folders";
const many = (number, name) => number.toLocaleString("en-US") + " " + name + (number === 1 ? "" : "s");

const hasFolders = ({sources, unread}) => sources.length + unread.length > 0;
const showsFolders = open => Boolean(open.folders) || open.place === "documents" && !open.document && !PHONE && Boolean(documents) && !documents.error && !hasFolders(documents.list);

function tellMenu(list) {
  document.querySelector(".rail>[data-place=documents]")?.toggleAttribute("data-empty", !hasFolders(list));
}

function foldersButton() {
  const open = button("Folders", () => { location.hash = FOLDERS; });
  open.dataset.key = "folders";
  if (route().folders) open.setAttribute("aria-current", "page");
  if (!hasFolders(documents.list)) open.className = "narrow";
  return open;
}

function folderNotes({sources, unread}) {
  const broken = sources.filter(source => source.problem).length;
  const notes = [...(broken ? [many(broken, "folder") + " cannot be read"] : []), ...unread.map(({file}) => file + " cannot be read")];
  return notes.map(note => el("p", "", link("red", FOLDERS, note)));
}

function phonesText() {
  const phones = works?.phones?.added?.length || 0;
  return !phones ? "" : phones === 1 ? "Your phone can read them too." : "Your " + phones + " phones can read them too.";
}

const whatItLists = only => only ? ["Only ", el("code", "", only), " folders"] : ["Everything inside"];
const lastName = path => path === "~" ? "Home" : folder(path);

const stoppedFolders = new Map();
const change = {folder: "", at: 0, isSent: false, problem: ""};
let freshFolder = "";

addEventListener("hashchange", () => {
  if (route().place !== "documents") {
    stoppedFolders.clear();
    freshFolder = "";
  }
  if (!route().folders) change.problem = "";
});

const canChange = ({unread}) => isAtFixedAddress && !PHONE && !unread.some(({file}) => file === "folders.json");

const stoppedQuery = () => [...stoppedFolders.keys()].map((name, i) => (i ? "&" : "?") + "stopped=" + encodeURIComponent(name)).join("");

function folderRows({sources, stopped: known}) {
  for (const [name, stopped] of stoppedFolders) if (documents.at > stopped.at && sources.some(source => source.folder === name)) stoppedFolders.delete(name);
  const isBefore = ({folder}) => !stoppedFolders.has(folder);
  const rows = [...sources.filter(isBefore), ...known.filter(isBefore).map(row => ({...row, isStopped: true}))];
  const stopped = [...stoppedFolders.values()].sort((a, b) => a.index - b.index);
  for (const {source, index} of stopped) {
    const read = known.find(row => row.folder === source.folder);
    rows.splice(index, 0, {...source, ...read, isStopped: true, isReadAgain: Boolean(read), canUndo: true});
  }
  return rows;
}

function drawFolders() {
  if (shown.pick === FOLDERS && documents && !documents.error) draw(app, foldersView(documents.list));
}

async function changeFolder(action, source, body, done) {
  Object.assign(change, {folder: source.folder, isSent: true, problem: ""});
  drawFolders();
  const answer = await send("folders/" + action, {folder: source.folder, ...body});
  Object.assign(change, {at: Date.now(), isSent: false});
  if (answer.problem) change.problem = (answer.status ? source.path + " is as it was. " : "") + capital(answer.problem);
  else done(answer);
  drawFolders();
  await readDocuments(true);
}

function folderButton(source, text, press) {
  const node = button(text, press);
  node.dataset.key = text + " " + source.folder;
  node.setAttribute("aria-label", text + " " + source.path);
  node.disabled = change.isSent;
  const wait = change.folder === source.folder && !change.isSent ? change.at + HOLD_MS - Date.now() : 0;
  if (wait > 0) {
    node.inert = true;
    setTimeout(() => {
      node.inert = false;
      if (node.isConnected && document.activeElement === document.body) node.focus({preventScroll: true});
    }, wait);
  }
  return node;
}

function stopFolderButton(source, index) {
  return folderButton(source, "Stop listing", () => changeFolder("stop", source, {}, ({at}) => {
    stoppedFolders.set(source.folder, {source, index, place: at, at: Date.now()});
  }));
}

function undoButton(source) {
  const place = stoppedFolders.get(source.folder)?.place ?? null;
  return folderButton(source, source.canUndo ? "Undo" : "List again", () => changeFolder("undo", source, {at: place}, ({isListed}) => {
    stoppedFolders.delete(source.folder);
    toast(lastName(source.path) + (isListed ? " is listed again." : " comes back when config.yaml is repaired."));
  }));
}

const nameOf = ({path, only}) => path + (only ? " (only " + only + ")" : "");

function stoppedText({still, isGone, isReadAgain, canUndo}) {
  if (still) return "Stopped on this page. " + nameOf(still) + " still lists " + (still.isAll ? "its documents." : "a part of it.");
  if (!canUndo || !isReadAgain) return "Stopped on this page";
  return "Not listed any more." + (isGone ? "" : " Your files are still there.");
}

function stoppedRow(source, isChanging) {
  const said = stoppedText(source);
  const cell = el("td", "wide", said);
  cell.colSpan = PHONE ? 2 : 3;
  return el("tr", "off", el("td", "", nameOf(source), el("small", "", said)), cell, el("td", "slim"),
    isChanging ? el("td", "", el("div", "choices", undoButton(source))) : null);
}

function folderRow(source, index, isChanging) {
  const {path, only, from, documents, places, inside, problem} = source;
  if (source.isStopped) return stoppedRow(source, isChanging);
  const says = () => problem ? [el("span", "red", problem)] : inside ? ["Already in " + inside]
    : [...whatItLists(only), only && places ? " in " + many(places, "place") : ""];
  return el("tr", source.folder === freshFolder ? "fresh" : "", el("td", "", path, el("small", "", ...says())), el("td", "wide" + (problem ? "" : " soft"), ...says()),
    PHONE ? null : el("td", "wide soft", from === "config" ? "config.yaml" : "This page"),
    el("td", "number", problem ? "" : documents.toLocaleString("en-US")),
    isChanging ? el("td", "", el("div", "choices", stopFolderButton(source, index))) : null);
}

function unreadNotice({file, why}) {
  const missing = file === "folders.json"
    ? ["senpai cannot read all of ", el("code", "", file), ", so folders are missing here and you cannot change the list. Repair the file, or delete it to start again from your config. ", capital(why) + "."]
    : ["The folders in ", el("code", "", file), " are missing here, because senpai cannot read it. ", capital(why) + "."];
  return el("p", "notice offline", ...missing);
}

function changeNotice() {
  if (!change.problem) return null;
  const notice = el("p", "notice offline", change.problem);
  notice.setAttribute("role", "alert");
  return notice;
}

function whoReads(count) {
  if (PHONE) return ["Change the folders on your computer."];
  if (isAtFixedAddress) return [count ? phonesText() : ""];
  return ["This address can only show the folders. To change them here, set up the fixed address with ", el("code", "", "senpai address"), ", or write them in ", el("code", "", "config.yaml"), "."];
}

function addButton(className) {
  const node = button("Add a folder", () => pickFolder(""));
  node.className = className;
  node.dataset.key = "add folder";
  return node;
}

function firstFolderView() {
  return el("section", "question first", heading("Which folders hold your documents?"),
    el("p", "lead", "senpai lists their Markdown files here. It never changes them."), addButton("open"));
}

function foldersView(list) {
  const {documents: all, unread} = list;
  const isChanging = canChange(list);
  const rows = folderRows(list);
  if (isChanging && !rows.length && !unread.length) return [link("back", "#/documents", "‹ Documents"), firstFolderView()];
  return [
    link("back", "#/documents", "‹ Documents"), changeNotice(), ...unread.map(unreadNotice),
    el("div", "head", el("div", "top keeps", heading("Folders"), isChanging ? addButton("primary") : null), el("p", "", (rows.length ? many(all.length, "document") : "No folder yet") + ". ", ...whoReads(all.length))),
    rows.length ? el("table", "programs folders",
      el("thead", "", el("tr", "", headCell(["Folder", null]), headCell(["What it lists", null, "wide"]), PHONE ? null : headCell(["Added in", null, "wide"]), headCell(["Documents", null, "number"]), isChanging ? headCell(["", null]) : null)),
      el("tbody", "", ...rows.map((source, index) => folderRow(source, index, isChanging)))) : null,
  ];
}

function foldersDetail() {
  const waits = text => ({body: text, parts: () => [link("back", "#/documents", "‹ Documents"), heading("Folders"), el("p", "none", text)]});
  if (!documents) return waits("Reading your folders…");
  const {list, error} = documents;
  if (error) return waits(error);
  const body = JSON.stringify([list.sources, list.stopped, list.unread, list.documents.length, phonesText(), [...stoppedFolders.keys()], change, freshFolder]);
  return {body, parts: () => foldersView(list)};
}

let adding = null;

const keepDoubleClickOffNextStep = event => { if (event.detail > 1) event.stopPropagation(); };

function showAdding(...parts) {
  if (!adding) {
    const box = el("dialog");
    box.id = "add";
    box.setAttribute("aria-label", "Add a folder");
    box.addEventListener("click", keepDoubleClickOffNextStep, true);
    box.addEventListener("click", event => { if (event.target === box) box.close(); });
    box.addEventListener("close", () => {
      box.remove();
      adding = null;
      (app.querySelector("[data-key='add folder']") || app.querySelector("h1"))?.focus({preventScroll: true});
    });
    document.body.append(box);
    box.showModal();
    adding = {box};
  }
  adding.step = {};
  adding.box.replaceChildren(...parts.filter(Boolean));
  const title = adding.box.querySelector("h2");
  title.tabIndex = -1;
  title.focus({preventScroll: true});
  return adding.step;
}

async function lookAt(look, at) {
  const answer = await ask("folders/" + look + "?at=" + encodeURIComponent(at)).catch(() => null);
  try {
    return JSON.parse(answer.body);
  } catch {
    return {error: "The senpai service did not answer. Close this, run senpai open and try again."};
  }
}

const fullPath = at => at ? "~/" + at : "~";
const withClass = (className, node) => Object.assign(node, {className});
const cancelButton = text => withClass("quiet", button(text, () => adding.box.close()));

function crumbsTo(at) {
  const names = at ? at.split("/") : [];
  const steps = names.map((_, i) => names.slice(0, i).join("/"));
  return el("div", "crumbs", ...steps.flatMap(step => [button(lastName(fullPath(step)), () => pickFolder(step)), el("i", "", "›")]), el("b", "", lastName(fullPath(at))));
}

function folderChoice(at, {name, isListed, only}) {
  const node = button("", () => pickFolder(at ? at + "/" + name : name));
  node.append(icon("folder"), el("span", "", name), el("small", "", isListed ? "Listed" : only ? "Only " + only + " listed" : ""), el("span", "chevron"));
  return node;
}

function folderChoices(at, {error, folders, left}) {
  if (error) return [el("p", "red", error)];
  if (!folders.length) return [el("p", "", "No folder inside.")];
  const sorted = [...folders].sort((a, b) => a.name.localeCompare(b.name, "en", {numeric: true}));
  return [...sorted.map(one => folderChoice(at, one)), left ? el("p", "", many(left, "more folder") + " not shown. Write the path of one in config.yaml.") : ""];
}

async function pickFolder(at) {
  const inside = el("div", "dirs", el("p", "", "Reading folders…"));
  const choose = withClass(at ? "primary" : "", button("Choose " + lastName(fullPath(at)), () => chooseWay(at)));
  choose.disabled = true;
  const step = showAdding(el("h2", "", "Add a folder"), crumbsTo(at), inside, el("div", "choices", cancelButton("Cancel"), choose));
  const answer = await lookAt("inside", at);
  if (step !== adding?.step) return;
  inside.replaceChildren(...folderChoices(at, answer).filter(Boolean));
  choose.disabled = Boolean(answer.error);
}

function wayNote({documents, isMore, copied, places, left}) {
  if (isMore) return el("p", "red", "The list would open slowly. Choose a smaller folder.");
  if (copied) return el("p", "red", copied.documents.toLocaleString("en-US") + " are README and CHANGELOG files in " + copied.folder + ". They look like copied libraries.");
  if (places) return el("p", "", "In " + places.join(", ") + (left ? " and " + left + " more" : ""));
  return documents ? null : el("p", "", "New Markdown files will show up in the list.");
}

const wayCount = ({documents, isMore, isListed}) => isListed ? "Listed" : !isMore ? many(documents, "document") : documents ? "More than " + documents.toLocaleString("en-US") : "Not counted";
const addText = way => !way ? "Add" : way.isMore ? "Add anyway" : way.documents ? "Add " + many(way.documents, "document") : "Add this folder";

function coveredFolder(at, {path, cover}) {
  const name = lastName(path);
  showAdding(el("h2", "", name + " is listed already"),
    el("p", "", cover === path ? "All documents in " + path + " are in the list." : "It is inside " + cover + ", and everything in there is in the list."),
    el("div", "choices", cancelButton("Close"), withClass("primary", button("Choose another folder", () => pickFolder(at)))));
}

async function chooseWay(at) {
  const path = fullPath(at);
  const top = () => [el("h2", "", "What to list from " + lastName(path)), el("p", "at", path)];
  const back = () => pickFolder(at);
  const waits = Object.assign(withClass("primary", button("Add", () => {})), {disabled: true});
  const said = el("p", "", "Counting documents…");
  const step = showAdding(...top(), el("div", "ways", said), el("div", "choices", withClass("quiet", button("Back", back)), waits));
  const answer = await lookAt("count", at);
  if (step !== adding?.step) return;
  if (answer.error) return said.replaceWith(el("p", "red", answer.error));
  if (answer.cover) return coveredFolder(at, answer);

  const {ways} = answer;
  let chosen = ways.some(way => way.isListed) ? null : ways[0];
  const error = el("p", "error");
  error.setAttribute("role", "alert");
  const choices = el("div", "choices");
  const options = ways.map(way => {
    const node = button("", () => { chosen = way; show(); });
    node.append(...[el("i"), el("b", "", ...whatItLists(way.only)), el("span", "end", wayCount(way)), way.isListed && way.isMore ? null : wayNote(way)].filter(Boolean));
    node.setAttribute("role", "radio");
    node.disabled = way.isListed;
    return node;
  });
  const show = () => {
    options.forEach((node, i) => node.setAttribute("aria-checked", String(ways[i] === chosen)));
    const isHuge = Boolean(chosen?.isMore);
    const add = withClass(isHuge ? "" : "primary", button(addText(chosen), () => addFolder(at, chosen, error)));
    add.disabled = !chosen;
    const other = withClass(isHuge ? "primary" : "quiet", button(isHuge ? "Choose another folder" : "Back", back));
    choices.replaceChildren(...isHuge ? [add, other] : [other, add]);
  };
  show();
  const group = el("div", "ways", ...options);
  group.setAttribute("role", "radiogroup");
  group.setAttribute("aria-label", "What to list");
  showAdding(...top(), group, phonesText() ? el("p", "reach", icon("phones"), phonesText()) : null, error, choices);
}

async function addFolder(at, way, error) {
  const {box, step} = adding;
  const buttons = [...box.querySelectorAll("button")].filter(node => !node.disabled);
  buttons.forEach(node => { node.disabled = true; });
  error.textContent = "";
  const answer = await send("folders/add", {at, only: way.only});
  if (answer.problem) {
    const problem = (answer.status || answer.notSent ? "Not added. " : "") + capital(answer.problem);
    buttons.forEach(node => { node.disabled = false; });
    if (step === adding?.step) error.textContent = problem;
    else change.problem = problem;
  } else {
    const name = lastName(fullPath(at));
    freshFolder = answer.folder;
    stoppedFolders.delete(answer.folder);
    toast(answer.replaced ? name + " now lists everything." : way.isMore || !way.documents ? name + " is listed." : many(way.documents, "document") + " added.");
    if (step === adding?.step) box.close();
    location.hash = FOLDERS;
  }
  await readDocuments(true);
}
