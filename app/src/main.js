const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const app = document.getElementById("app");
const refresh = document.getElementById("refresh");
const clearAll = document.getElementById("clear-all");

const CI_ICON = { success: "✓", failure: "✗", pending: "•", none: "–", unknown: "?" };

function escapeHtml(s) {
  return s.replace(/[&<>"']/g, (c) =>
    ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c])
  );
}

function itemRow(item) {
  const dot = item.unseen ? `<span class="unseen-dot" title="Unseen"></span>` : "";
  return `
    <button class="item${item.unseen ? " is-unseen" : ""}" data-url="${escapeHtml(item.url)}" data-repo="${escapeHtml(item.repo)}" data-number="${item.number}">
      <div class="title">${dot}${escapeHtml(item.title)}</div>
      <div class="meta">
        <span class="repo">${escapeHtml(item.repo)} #${item.number}</span>
        <span class="ci ci-${item.ci}" title="${escapeHtml(item.ci_label)}">${CI_ICON[item.ci] || "?"}</span>
        <span class="review review-${item.review}">${escapeHtml(item.review_label)}</span>
      </div>
      ${item.reason ? `<div class="reason">${escapeHtml(item.reason)}</div>` : ""}
    </button>`;
}

function setUnseenCount(n) {
  clearAll.hidden = !n;
  clearAll.textContent = n ? `Clear all (${n})` : "";
}

function render(inbox) {
  setUnseenCount(inbox.unseen_count || 0);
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
    el.addEventListener("click", () => openAndAck(el))
  );
}

// Opening a PR from its row is also the acknowledge action: clear its dot and
// update the count locally (the next poll re-confirms from the persisted set).
async function openAndAck(el) {
  invoke("open_url", { url: el.dataset.url });
  if (!el.classList.contains("is-unseen")) return;
  el.classList.remove("is-unseen");
  el.querySelector(".unseen-dot")?.remove();
  try {
    const remaining = await invoke("acknowledge", {
      repo: el.dataset.repo,
      number: Number(el.dataset.number),
    });
    setUnseenCount(remaining);
  } catch (e) {
    console.error("acknowledge failed", e);
  }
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

clearAll.addEventListener("click", async () => {
  try {
    await invoke("clear_unseen");
    setUnseenCount(0);
    app.querySelectorAll(".item.is-unseen").forEach((el) => {
      el.classList.remove("is-unseen");
      el.querySelector(".unseen-dot")?.remove();
    });
  } catch (e) {
    console.error("clear all failed", e);
  }
});

// Background poller pushes a fresh inbox whenever the queue moves.
listen("inbox-updated", (e) => render(e.payload));

// --- Settings ---------------------------------------------------------------

const settings = document.getElementById("settings");
const settingsToggle = document.getElementById("settings-toggle");
const settingsStatus = document.getElementById("settings-status");
const settingsFeedback = document.getElementById("settings-feedback");
const tokenInput = document.getElementById("token-input");

const signinView = document.getElementById("signin");
const signedInView = document.getElementById("signed-in");

const SOURCE_NOTE = {
  keychain: " (stored in your macOS keychain)",
  env: " (via the GITHUB_TOKEN environment variable)",
};

async function refreshStatus() {
  settingsStatus.textContent = "Checking…";
  const status = await invoke("auth_status");
  const signedIn = Boolean(status.login);
  signinView.hidden = signedIn;
  signedInView.hidden = !signedIn;
  if (signedIn) {
    settingsStatus.textContent = `Signed in as ${status.login}${SOURCE_NOTE[status.source] || ""}.`;
  } else if (status.configured) {
    settingsStatus.textContent = "A token is set but GitHub didn't accept it — sign in again.";
  } else {
    settingsStatus.textContent = "Not signed in — Lineup can't reach GitHub until you sign in.";
  }
}

function openSettings() {
  app.hidden = true;
  settings.hidden = false;
  refresh.hidden = true;
  settingsToggle.textContent = "←";
  settingsToggle.title = "Back";
  settingsFeedback.textContent = "";
  tokenInput.value = "";
  resetSignin();
  refreshStatus();
  loadPrefs();
}

function closeSettings() {
  settings.hidden = true;
  app.hidden = false;
  refresh.hidden = false;
  settingsToggle.textContent = "⚙";
  settingsToggle.title = "Settings";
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
    const login = await invoke("save_token", { token });
    tokenInput.value = "";
    settingsFeedback.textContent = `Signed in as ${login}.`;
    await refreshStatus();
    load();
  } catch (e) {
    settingsFeedback.textContent = String(e);
  }
});

// --- Preferences -------------------------------------------------------------

const scopeInput = document.getElementById("scope-input");
const pollInput = document.getElementById("poll-input");
const notifyChecks = () => Array.from(document.querySelectorAll(".notify-cat"));

async function loadPrefs() {
  const config = await invoke("get_config");
  scopeInput.value = config.scope.join("\n");
  pollInput.value = config.poll_interval_override_secs
    ? Math.round(config.poll_interval_override_secs / 60)
    : "";
  const muted = new Set(config.muted_categories);
  notifyChecks().forEach((c) => (c.checked = !muted.has(c.value)));
}

document.getElementById("prefs-save").addEventListener("click", async () => {
  const scope = scopeInput.value
    .split("\n")
    .map((s) => s.trim())
    .filter(Boolean);
  const minutes = parseInt(pollInput.value, 10);
  const config = {
    scope,
    poll_interval_override_secs: minutes > 0 ? minutes * 60 : null,
    muted_categories: notifyChecks().filter((c) => !c.checked).map((c) => c.value),
  };
  try {
    await invoke("save_config", { config });
    settingsFeedback.textContent = "Preferences saved.";
    load();
  } catch (e) {
    settingsFeedback.textContent = String(e);
  }
});

// --- Device-flow sign-in -----------------------------------------------------

const signinStart = document.getElementById("signin-start");
const signinProgress = document.getElementById("signin-progress");
const signinCode = document.getElementById("signin-code");
const signinStatus = document.getElementById("signin-status");
let verificationUri = null;

function resetSignin() {
  signinProgress.hidden = true;
  signinStart.hidden = false;
  verificationUri = null;
}

signinStart.addEventListener("click", async () => {
  settingsFeedback.textContent = "";
  signinStart.hidden = true;
  signinProgress.hidden = false;
  signinCode.textContent = "…";
  signinStatus.textContent = "Requesting a code from GitHub…";
  try {
    const code = await invoke("start_device_login");
    verificationUri = code.verification_uri;
    signinCode.textContent = code.user_code;
    signinStatus.textContent = "Waiting for you to authorize…";
    invoke("open_url", { url: verificationUri });
  } catch (e) {
    signinStatus.textContent = String(e);
  }
});

document.getElementById("signin-open").addEventListener("click", () => {
  if (verificationUri) invoke("open_url", { url: verificationUri });
});

document.getElementById("signin-cancel").addEventListener("click", resetSignin);

// The backend polls on a thread and emits once sign-in resolves.
listen("device-login", async (e) => {
  const { ok, login, error } = e.payload;
  if (ok) {
    settingsFeedback.textContent = `Signed in as ${login}.`;
    resetSignin();
    await refreshStatus();
    load();
  } else {
    signinStatus.textContent = error || "Sign-in failed.";
  }
});

async function signOut() {
  try {
    await invoke("clear_token");
    settingsFeedback.textContent = "Signed out.";
    await refreshStatus();
  } catch (e) {
    settingsFeedback.textContent = String(e);
  }
}

document.getElementById("signout").addEventListener("click", signOut);
document.getElementById("token-clear").addEventListener("click", signOut);

load();
