// Characters
const crew = ["KochuKunj", "Ammachi", "Appooppan", "Chechi", "Chettan", "Maveli", "Molu", "Monu", "Aashaan", "Ganga", "Dasan", "Vijayan", "Unniyarcha", "Kochunni", "Clara", "Balan", "Georgekutty", "Moosakka", "Pappan", "Ramanan", "Sethu"];
document.getElementById("faces").innerHTML = crew
  .map((n) => `<li><img src="faces/${n.toLowerCase()}.svg" alt="" width="112" height="112" loading="lazy"><span>${n}</span></li>`)
  .join("");

// Approval card in the example chat
const ask = document.getElementById("ask");
const reply = document.getElementById("reply");
const answers = {
  allow: "Sent. Northwind has the invoice.",
  deny: "Okay, not sent. The invoice is saved in your folder.",
};
ask.addEventListener("click", (e) => {
  const answer = e.target.dataset.answer;
  if (!answer) return;
  ask.hidden = true;
  reply.innerHTML = `<div class="msg"><img src="faces/kochukunj.svg" alt="" width="40" height="40"><p><b>KochuKunj</b>${answers[answer]}</p></div><button class="again" type="button">Ask me again</button>`;
  const again = reply.querySelector("button");
  again.focus({ preventScroll: true });
  again.onclick = () => {
    reply.textContent = "";
    ask.hidden = false;
    ask.querySelector("button").focus({ preventScroll: true });
  };
});

// GitHub stars: shown only when GitHub answers; the button works without them.
fetch("https://api.github.com/repos/AbyvargheseMandapathel/kochukunj")
  .then((r) => (r.ok ? r.json() : Promise.reject()))
  .then((repo) => {
    const n = repo.stargazers_count;
    if (typeof n !== "number" || n < 1) return;
    const stars = document.getElementById("stars");
    stars.textContent = n >= 1000 ? `${(n / 1000).toFixed(1).replace(/\.0$/, "")}k` : String(n);
    stars.setAttribute("aria-label", `${n} stars`);
    stars.hidden = false;
  })
  .catch(() => {});
