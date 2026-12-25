const PHONE = "phone" in document.documentElement.dataset;

// A phone that was removed gets the page that adds it.
async function readFrom(url, options) {
  const answer = await fetch(url, {cache: "no-store", ...options});
  if (PHONE && answer.status === 401) location.reload();
  return answer;
}

async function postAction(url, body, options = {}) {
  // The page has the policy "no-referrer", and under it a browser may send "Origin: null".
  const fromPhone = PHONE ? {credentials: "same-origin", referrerPolicy: "same-origin", headers: {...options.headers, "Senpai-Page": "1"}} : {};
  return fetch(url, {method: "POST", cache: "no-store", ...options, ...fromPhone, body}).catch(() => {
    throw new Error("No answer came back, so this is maybe done. Reload this page and look before you try again.");
  });
}
