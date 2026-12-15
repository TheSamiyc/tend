// Runs in a sandbox. `tend` is the only way to reach the app.
const pad = (n) => String(n).padStart(2, "0");
const ymd = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const addDays = (n) => { const d = new Date(); d.setDate(d.getDate() + n); return d; };

tend.ui.addView({ title: "Day summary" });

async function render() {
  const [today, week, events] = await Promise.all([
    tend.tasks.dueBetween("1970-01-01", ymd(addDays(1))),
    tend.tasks.dueBetween(ymd(addDays(1)), ymd(addDays(8))),
    tend.events.between(ymd(new Date()), ymd(addDays(1))),
  ]);
  document.body.innerHTML = `
    <h1>Day summary</h1>
    <div class="cards">
      <div class="card"><b>${today.length}</b><span>due today or overdue</span></div>
      <div class="card"><b>${events.length}</b><span>events today</span></div>
      <div class="card"><b>${week.length}</b><span>due in the next 7 days</span></div>
    </div>
    <button id="plan">Add "Plan tomorrow" for this evening</button>`;
  document.getElementById("plan").onclick = async () => {
    try {
      await tend.tasks.create({ title: "Plan tomorrow", due: ymd(new Date()) + "T20:00", tags: ["planning"] });
      tend.notify("Day summary", "Added \"Plan tomorrow\" at 8 PM.").catch(() => {});
    } catch (err) {
      document.getElementById("plan").insertAdjacentHTML("afterend", `<p class="muted">Couldn't add it: ${err.message}</p>`);
    }
  };
}

tend.on("data-changed", render);
render();
