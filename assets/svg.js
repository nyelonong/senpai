// A few lines of SVG can cost a browser minutes and gigabytes, in more ways than
// a list of bad ones can hold. So only what is known to be cheap is drawn.
const SVG = "image/svg+xml";
const SVG_SPACE = "http://www.w3.org/2000/svg";
const words = text => new Set(text.trim().split(/\s+/));
const SVG_PARTS = words("svg g a defs symbol use title desc path rect circle ellipse line polyline polygon text tspan linearGradient radialGradient stop marker clipPath style");
const SVG_LISTS = words("d points x y dx dy rotate");
const SVG_ATTRIBUTES = words(`href class id style type media version width height viewBox preserveAspectRatio transform x1 x2 y1 y2 cx cy r rx ry fx fy fr
  gradientUnits gradientTransform spreadMethod offset markerWidth markerHeight markerUnits orient refX refY clipPathUnits textLength lengthAdjust baseProfile zoomAndPan contentStyleType contentScriptType`);
const CSS_PROPERTIES = words(`fill fill-opacity fill-rule stroke stroke-width stroke-linecap stroke-linejoin stroke-miterlimit stroke-opacity stroke-dasharray stroke-dashoffset
  opacity color display visibility overflow clip-path clip-rule marker-start marker-end stop-color stop-opacity paint-order shape-rendering text-rendering
  color-interpolation font font-family font-size font-style font-weight font-variant font-stretch text-anchor text-align text-decoration dominant-baseline alignment-baseline
  letter-spacing word-spacing line-height white-space width height background background-color enable-background`);
const CSS_FUNCTIONS = /^(rgba?|hsla?|matrix|translate|scale|rotate|skew[xy]|url)$/i;
const PLAIN_SHEET = /^(?:\s*[\w.#*-]+(?:\s*,\s*[\w.#*-]+)*\s*\{[^{}()@\\]*\})*\s*$/;
const NOT_DRAWN = /^(role|focusable|tabindex|content|xmlns|on.*|data-.*|aria-.*)$/;
const NOT_A_LENGTH = /^(style|href|id|class)$/;
const LENGTH = /^([rc]?[xy]|[xy][12]|r|width|height)$/;
const MAX_VALUE = 200;
const MAX_SHEET = 50000;
// Measured in Chrome: each of these limits is at most a few seconds of work.
const MAX_ELEMENTS = 10000;
const MAX_LETTERS = 2e6;
// A letter of a text, and a place for one letter, cost more than a letter of a path.
const TEXT_WEIGHT = 10;
const MAX_FONTS = 20;
const MAX_FONT_NAMES = 6;
const MAX_GRADIENT_WORK = 2e8;
const MAX_DASH_WORK = 6e8;
const MAX_RULE_WORK = 2e7;

function readSvg(text) {
  if (text.split("<").length > 2 * MAX_ELEMENTS) return {why: "too complex to show"};
  const drawing = new DOMParser().parseFromString(text, SVG), root = drawing.documentElement;
  if (drawing.querySelector("parsererror")) return {why: "cannot be shown"};
  removeNotes(root);
  if (root.namespaceURI !== SVG_SPACE || !isPlainSvg([root, ...root.querySelectorAll("*")])) return {why: "too complex to show"};
  // The file can name an encoding or a style sheet before its first element.
  return {blob: new Blob([new XMLSerializer().serializeToString(root)], {type: SVG})};
}

// Editors keep notes of their own in a drawing, and nothing of them is drawn.
function removeNotes(root) {
  for (const element of root.querySelectorAll("*")) if (element.namespaceURI !== SVG_SPACE || element.localName === "metadata") element.remove();
  for (const element of [root, ...root.querySelectorAll("*")]) {
    const isNote = ({localName, namespaceURI}) => NOT_DRAWN.test(localName) || namespaceURI && localName !== "href";
    for (const attribute of [...element.attributes].filter(isNote)) element.removeAttributeNode(attribute);
  }
}

function namesIn(value) {
  if (/\\|--|\/\*|inherit/i.test(value)) return null;
  const names = [], parts = value.split("(");
  for (let i = 1; i < parts.length; i++) {
    const [called] = parts[i - 1].slice(-12).match(/[\w-]*$/);
    if (!CSS_FUNCTIONS.test(called)) return null;
    if (called.toLowerCase() !== "url") continue;
    const [, name] = /^["']?#([\w.:-]+)["']?\)/.exec(parts[i]) || [];
    if (!name) return null;
    names.push(name);
  }
  return names;
}

function stylesIn(css) {
  const pairs = css.split(";").filter(pair => pair.trim()).map(pair => pair.split(":"));
  return pairs.map(([name, ...value]) => ({name: name.trim().toLowerCase(), value: value.join(":")}));
}

const isPlainStyle = ({name, value}) => CSS_PROPERTIES.has(name) && value.length <= MAX_VALUE && (name !== "stroke-dasharray" || /^(\s*none\s*|[\d.,\spx]+)$/.test(value));

// Each value of an element, or null when one is not on the lists.
function stylesOf({localName: kind, attributes, textContent}) {
  const styles = kind === "style" ? [...textContent.matchAll(/\{([^}]*)\}/g)].flatMap(([, rule]) => stylesIn(rule)) : [];
  for (const {localName: name, value} of attributes) {
    if (NOT_DRAWN.test(name) || SVG_LISTS.has(name)) continue;
    if (name === "style") styles.push(...stylesIn(value));
    else if (CSS_PROPERTIES.has(name)) styles.push({name, value});
    else if (!SVG_ATTRIBUTES.has(name) || value.length > MAX_VALUE && name !== "href") return null;
  }
  return styles.every(isPlainStyle) ? styles : null;
}

function namesOfParts(element) {
  const {localName: kind, attributes, parentNode, textContent} = element, styles = stylesOf(element);
  if (!styles || !SVG_PARTS.has(kind) || parentNode?.localName === "style" || kind === "style" && (textContent.length > MAX_SHEET || !PLAIN_SHEET.test(textContent))) return null;
  const names = [];
  for (const {value} of [...styles, ...[...attributes].filter(({localName}) => /transform$/i.test(localName))]) {
    const found = namesIn(value);
    if (!found) return null;
    names.push(...found);
  }
  for (const {localName, value} of attributes) {
    if (localName !== "href" || kind === "a") continue;
    if (!/^#[\w.:-]+$/.test(value)) return null;
    names.push(value.slice(1));
  }
  return names;
}

function lettersOfElement({localName: kind, attributes, childNodes}) {
  const isText = kind === "text" || kind === "tspan", weightOf = name => isText && SVG_LISTS.has(name) ? TEXT_WEIGHT : 1;
  const drawn = [...attributes].filter(({localName}) => !NOT_DRAWN.test(localName) && localName !== "href").map(({localName, value}) => value.length * weightOf(localName));
  const texts = [...childNodes].filter(({nodeType}) => nodeType !== 1).map(({data}) => data.length * (isText ? TEXT_WEIGHT : 1));
  return [...drawn, ...texts].reduce((sum, letters) => sum + letters, 20);
}

const numbersIn = text => (text.replace(/#[\w.:-]+/g, "").match(/\d*\.?\d+(?:e[+-]?\d+)?/gi) || []).map(Number);

function hasFewFonts(elements) {
  const fonts = new Set(elements.flatMap(stylesOf).filter(({name}) => /^font(-family)?$/.test(name)).map(({value}) => value));
  return fonts.size <= MAX_FONTS && [...fonts].every(value => value.split(",").length <= MAX_FONT_NAMES);
}

// A line can be longer than its numbers say, as in r="200in".
const hasOtherUnit = value => /[\d.]\s*(?!px|e[+-]?\d)[a-z]/i.test(value) || numbersIn((value.match(/[\d.]+%/g) || []).join(" ")).some(number => number > 100);

// How many dashes the longest line of a picture can have.
function dashesIn(elements) {
  let longest = 0, shortest = Infinity;
  for (const [i, element] of elements.entries()) {
    for (const {name, value} of stylesOf(element)) {
      const numbers = numbersIn(value);
      if (i && /^(width|height)$/.test(name) && hasOtherUnit(value)) longest = Infinity;
      if (name !== "stroke-dasharray") longest = numbers.reduce((most, number) => Math.max(most, number), longest);
      else if (numbers.some(Boolean)) shortest = Math.min(shortest, numbers.reduce((sum, number) => sum + number, 0) / numbers.length);
    }
    for (const {localName, value} of element.attributes) {
      if (!SVG_LISTS.has(localName) && (!SVG_ATTRIBUTES.has(localName) || NOT_A_LENGTH.test(localName))) continue;
      longest = numbersIn(value).reduce((most, number) => Math.max(most, number), longest);
      if (i && LENGTH.test(localName) && hasOtherUnit(value)) longest = Infinity;
    }
  }
  return shortest === Infinity ? 0 : longest / shortest;
}

function sumsOf(numbers) {
  const sums = [0];
  for (const number of numbers) sums.push(sums.at(-1) + number);
  return sums;
}

function isPlainSvg(elements) {
  const places = new Map(elements.map((element, i) => [element, i])), named = new Map(), sizes = elements.map(() => 1);
  for (let i = elements.length - 1; i > 0; i--) sizes[places.get(elements[i].parentNode)] += sizes[i];
  elements.forEach(({id}, i) => { if (id && !named.has(id)) named.set(id, i); });
  const isKind = (i, ...kinds) => kinds.includes(elements[i].localName);
  const isGradient = i => isKind(i, "linearGradient", "radialGradient");
  const letters = elements.map(lettersOfElement), counts = elements.map(() => 1), isCopied = elements.map(() => 0);
  const inside = (sums, i) => sums[i + sizes[i]] - sums[i];
  const lettersUpTo = sumsOf(letters), copies = [];
  let gradientLetters = 0;
  for (const [from, element] of elements.entries()) {
    if (isGradient(from)) gradientLetters += inside(lettersUpTo, from);
    const names = namesOfParts(element);
    if (!names) return false;
    for (const to of names.map(name => named.get(name))) {
      if (to === undefined || isGradient(to)) continue;
      if (!isKind(from, "use") && !isKind(to, "clipPath", "marker")) return false;
      copies.push({from, to});
      isCopied[to] = 1;
      if (!isKind(from, "use")) continue;
      letters[from] += inside(lettersUpTo, to);
      counts[from] += sizes[to];
    }
  }
  const copiedUpTo = sumsOf(isCopied), countsUpTo = sumsOf(counts);
  let end = 0;
  const isInCopied = elements.map((_, i) => i < (end = Math.max(end, isCopied[i] && i + sizes[i])));
  let drawn = sumsOf(letters).at(-1);
  for (const {from, to} of copies) {
    // The parts inside an element take its markers from it.
    if (isInCopied[from] || inside(copiedUpTo, from)) return false;
    if (!isKind(from, "use")) drawn += inside(countsUpTo, from) * inside(lettersUpTo, to);
  }
  const count = countsUpTo.at(-1), rules = elements.reduce((sum, {textContent}, i) => sum + (isKind(i, "style") ? textContent.split(/[:,]/).length : 0), 0);
  return count <= MAX_ELEMENTS && drawn <= MAX_LETTERS && gradientLetters * count <= MAX_GRADIENT_WORK && rules * count <= MAX_RULE_WORK && hasFewFonts(elements) && dashesIn(elements) * drawn <= MAX_DASH_WORK;
}
