tend.ui.addView({ title: "Public holidays" });

document.body.innerHTML = `
  <h1>Public holidays</h1>
  <p>Add a country's public holidays to this profile's calendar as all-day events.</p>
  <label>Country code <input id="cc" value="CO" maxlength="2" size="3"></label>
  <label>Year <input id="year" type="number" value="${new Date().getFullYear()}"></label>
  <button id="go">Add holidays</button>
  <p id="out"></p>`;

document.getElementById("go").onclick = async () => {
  const out = document.getElementById("out");
  const cc = document.getElementById("cc").value.trim().toUpperCase();
  const year = Number(document.getElementById("year").value);
  out.textContent = "Fetching…";
  try {
    const res = await tend.fetch(`https://date.nager.at/api/v3/PublicHolidays/${year}/${cc}`);
    if (res.status !== 200) throw new Error(`the service answered ${res.status}`);
    const holidays = JSON.parse(res.body);
    // Skip ones already in the calendar.
    const existing = await tend.events.between(`${year}-01-01`, `${year + 1}-01-01`);
    const have = new Set(existing.map((o) => o.start + o.event.title));
    let added = 0;
    for (const h of holidays) {
      if (have.has(h.date + h.localName)) continue;
      await tend.events.create({ title: h.localName, start: h.date, all_day: true, notes: h.name });
      added++;
    }
    out.textContent = `Added ${added} holidays (${holidays.length - added} were already there).`;
  } catch (e) {
    out.textContent = `Couldn't add holidays: ${e.message ?? e}`;
  }
};
