const FOLDERS = "#/folders";
const many = (number, name) => number.toLocaleString("en-US") + " " + name + (number === 1 ? "" : "s");

function foldersButton() {
  const open = button("Folders", () => { location.hash = FOLDERS; });
  open.dataset.key = "folders";
  if (route().folders) open.setAttribute("aria-current", "page");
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

addEventListener("hashchange", () => {
  if (route().place !== "documents") stoppedFolders.clear();
  if (!route().folders) change.problem = "";
});

const canChange = ({unread}) => isAtFixedAddress && !PHONE && !unread.some(({file}) => file === "folders.json");

function folderRows(sources) {
  for (const [name, stopped] of stoppedFolders) if (documents.at > stopped.at && sources.some(source => source.folder === name)) stoppedFolders.delete(name);
  const rows = sources.filter(source => !stoppedFolders.has(source.folder));
  const stopped = [...stoppedFolders.values()].sort((a, b) => a.index - b.index);
  for (const {source, index} of stopped) rows.splice(index, 0, {...source, isStopped: true});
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
  return folderButton(source, "Undo", () => changeFolder("undo", source, {at: stoppedFolders.get(source.folder).place}, () => {
    stoppedFolders.delete(source.folder);
    toast(lastName(source.path) + " is listed again.");
  }));
}

function stoppedRow(source) {
  const said = "Not listed any more. Your files are still there.";
  const cell = el("td", "wide", said);
  cell.colSpan = 3;
  return el("tr", "off", el("td", "", source.path, el("small", "", said)), cell, el("td", "slim"), el("td", "", el("div", "choices", undoButton(source))));
}

function folderRow(source, index, isChanging) {
  const {path, only, from, documents, places, inside, problem} = source;
  if (source.isStopped) return stoppedRow(source);
  const says = () => problem ? [el("span", "red", problem)] : inside ? ["Already in " + inside]
    : [...whatItLists(only), only && places ? " in " + many(places, "place") : ""];
  return el("tr", "", el("td", "", path, el("small", "", ...says())), el("td", "wide" + (problem ? "" : " soft"), ...says()),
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

function foldersView(list) {
  const {documents: all, sources, unread} = list;
  const isChanging = canChange(list);
  const rows = folderRows(sources);
  return [
    link("back", "#/documents", "‹ Documents"), changeNotice(), ...unread.map(unreadNotice),
    el("div", "head", el("div", "top keeps", heading("Folders")), el("p", "", many(all.length, "document") + ". ", ...whoReads(all.length))),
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
  const body = JSON.stringify([list.sources, list.unread, list.documents.length, phonesText(), [...stoppedFolders.keys()], change]);
  return {body, parts: () => foldersView(list)};
}
