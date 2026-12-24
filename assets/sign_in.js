(async () => {
  "use strict";
  const enter = () => location.replace("/" + location.hash);
  try {
    const response = await fetch(location.pathname, {method: "POST", cache: "no-store"});
    const answer = await response.json();
    if (response.ok) localStorage.setItem("senpai-key", answer.key);
    if (response.ok || localStorage.getItem("senpai-key")) return enter();
    throw new Error("This link was used already or is too old. Run `senpai open` again and open the link that it prints.");
  } catch (failure) {
    document.getElementById("title").textContent = "Not signed in";
    document.getElementById("text").textContent = failure.message;
  }
})();
