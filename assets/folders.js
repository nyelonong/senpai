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

function folderRow({path, only, from, documents, places, inside, problem}) {
  const says = () => problem ? [el("span", "red", problem)] : inside ? ["Already in " + inside]
    : [...whatItLists(only), only && places ? " in " + many(places, "place") : ""];
  return el("tr", "", el("td", "", path, el("small", "", ...says())), el("td", "wide" + (problem ? "" : " soft"), ...says()),
    PHONE ? null : el("td", "wide soft", from === "config" ? "config.yaml" : "This page"),
    el("td", "number", problem ? "" : documents.toLocaleString("en-US")));
}

function unreadNotice({file, why}) {
  const missing = file === "folders.json"
    ? ["senpai cannot read all of ", el("code", "", file), ", so folders are missing here and you cannot change the list. Repair the file, or delete it to start again from your config. ", capital(why) + "."]
    : ["The folders in ", el("code", "", file), " are missing here, because senpai cannot read it. ", capital(why) + "."];
  return el("p", "notice offline", ...missing);
}

function foldersView({documents: all, sources, unread}) {
  return [
    link("back", "#/documents", "‹ Documents"), ...unread.map(unreadNotice),
    el("div", "head", el("div", "top keeps", heading("Folders")),
      el("p", "", [many(all.length, "document") + ".", PHONE ? "Change the folders on your computer." : phonesText()].filter(Boolean).join(" "))),
    sources.length ? el("table", "programs folders",
      el("thead", "", el("tr", "", headCell(["Folder", null]), headCell(["What it lists", null, "wide"]), PHONE ? null : headCell(["Added in", null, "wide"]), headCell(["Documents", null, "number"]))),
      el("tbody", "", ...sources.map(folderRow))) : null,
  ];
}

function foldersDetail() {
  if (!documents) return {body: "reading", parts: () => [link("back", "#/documents", "‹ Documents"), heading("Folders"), el("p", "none", "Reading your folders…")]};
  const {list, error} = documents;
  if (error) return {body: error, parts: () => [link("back", "#/documents", "‹ Documents"), heading("Folders"), el("p", "none", error)]};
  const body = JSON.stringify([list.sources, list.unread, list.documents.length, phonesText()]);
  return {body, parts: () => foldersView(list)};
}
