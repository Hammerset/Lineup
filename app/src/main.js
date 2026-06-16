const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const app = document.getElementById("app");
const refresh = document.getElementById("refresh");

const CI_ICON = { success: "✓", failure: "✗", pending: "•", none: "–", unknown: "?" };

function escapeHtml(s) {
  return s.replace(/[&<>"']/g, (c) =>
    ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c])
  );
}

function badge(item) {
  if (item.is_new) return `<span class="badge badge-new">NEW</span>`;
  if (item.changed) return `<span class="badge badge-changed">UPDATED</span>`;
  return "";
}

function itemRow(item) {
  return `
    <button class="item" data-url="${escapeHtml(item.url)}">
      <div class="title">${badge(item)}${escapeHtml(item.title)}</div>
      <div class="meta">
        <span class="repo">${escapeHtml(item.repo)} #${item.number}</span>
        <span class="ci ci-${item.ci}" title="${escapeHtml(item.ci_label)}">${CI_ICON[item.ci] || "?"}</span>
        <span class="review review-${item.review}">${escapeHtml(item.review_label)}</span>
      </div>
    </button>`;
}

function render(inbox) {
  if (!inbox.total) {
    app.innerHTML = `<div class="empty">Inbox zero 🎉<br /><small>Nothing waiting on you.</small></div>`;
    return;
  }
  app.innerHTML = inbox.groups
    .map(
      (g) => `
      <section>
        <h2>${escapeHtml(g.label)} <span class="count">${g.items.length}</span></h2>
        ${g.items.map(itemRow).join("")}
      </section>`
    )
    .join("");
  app.querySelectorAll(".item").forEach((el) =>
    el.addEventListener("click", () => invoke("open_url", { url: el.dataset.url }))
  );
}

async function load() {
  app.innerHTML = `<div class="loading">Loading…</div>`;
  try {
    render(await invoke("get_inbox"));
  } catch (e) {
    app.innerHTML = `<div class="error"><strong>Couldn't load</strong><br /><small>${escapeHtml(String(e))}</small></div>`;
  }
}

refresh.addEventListener("click", load);

// Background poller pushes a fresh inbox whenever the queue moves.
listen("inbox-updated", (e) => render(e.payload));

load();
