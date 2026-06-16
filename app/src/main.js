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
      ${item.reason ? `<div class="reason">${escapeHtml(item.reason)}</div>` : ""}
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

// --- Settings ---------------------------------------------------------------

const settings = document.getElementById("settings");
const settingsToggle = document.getElementById("settings-toggle");
const settingsStatus = document.getElementById("settings-status");
const settingsFeedback = document.getElementById("settings-feedback");
const tokenInput = document.getElementById("token-input");

const SOURCE_LABEL = {
  keychain: "Token stored in your macOS keychain.",
  env: "Using the GITHUB_TOKEN environment variable. Save one here to store it in the keychain.",
};

async function refreshStatus() {
  const status = await invoke("auth_status");
  settingsStatus.textContent = status.configured
    ? SOURCE_LABEL[status.source]
    : "No token set — PR Inbox can't reach GitHub until you add one.";
}

function openSettings() {
  app.hidden = true;
  settings.hidden = false;
  settingsFeedback.textContent = "";
  tokenInput.value = "";
  refreshStatus();
}

function closeSettings() {
  settings.hidden = true;
  app.hidden = false;
}

settingsToggle.addEventListener("click", () =>
  settings.hidden ? openSettings() : closeSettings()
);

document.getElementById("token-save").addEventListener("click", async () => {
  const token = tokenInput.value.trim();
  if (!token) {
    settingsFeedback.textContent = "Enter a token first.";
    return;
  }
  try {
    await invoke("save_token", { token });
    tokenInput.value = "";
    settingsFeedback.textContent = "Saved.";
    await refreshStatus();
    load();
  } catch (e) {
    settingsFeedback.textContent = String(e);
  }
});

document.getElementById("token-clear").addEventListener("click", async () => {
  try {
    await invoke("clear_token");
    settingsFeedback.textContent = "Cleared.";
    await refreshStatus();
  } catch (e) {
    settingsFeedback.textContent = String(e);
  }
});

load();
