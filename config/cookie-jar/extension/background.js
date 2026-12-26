// Cookie Jar: the toolbar button copies the current site's cookies into
// ~/.cookies/cookies.txt, through the native host (bin/cookie-jar-host,
// registered by scripts/install/install-cookie-jar.sh). An extension cannot
// write outside Downloads on its own.
//
// The "key" in manifest.json pins the extension ID that the host manifest
// allows; change one and the other has to follow.

const HOST = "local.cookie_jar";

// Second-level labels that are part of the public suffix (example.co.uk).
// Not the full public suffix list: good enough to pick a site's base domain.
const SUFFIX_SLDS = new Set(["co", "com", "org", "net", "ac", "gov", "edu", "ne", "or"]);

function baseDomain(host) {
  if (/^[\d.]+$/.test(host) || host.includes(":")) return host; // IP address
  const labels = host.split(".");
  if (labels.length <= 2) return host;
  const tld = labels[labels.length - 1];
  const sld = labels[labels.length - 2];
  const keep = tld.length === 2 && SUFFIX_SLDS.has(sld) ? 3 : 2;
  return labels.slice(-keep).join(".");
}

function badge(tabId, text, color) {
  chrome.action.setBadgeBackgroundColor({ tabId, color });
  chrome.action.setBadgeText({ tabId, text });
  setTimeout(() => chrome.action.setBadgeText({ tabId, text: "" }), 4000);
}

chrome.action.onClicked.addListener(async (tab) => {
  try {
    const url = new URL(tab.url);
    if (!/^https?:$/.test(url.protocol)) throw new Error("not a web page");
    const domain = baseDomain(url.hostname);
    // Everything on the base domain and its subdomains, so cookies set on
    // sibling hosts (api., cdn., accounts.) come along.
    // A private window has its own cookie store, and without a storeId
    // getAll() reads the regular one: a click in a private window would copy
    // the regular profile's (often logged-out) session instead.
    const stores = await chrome.cookies.getAllCookieStores();
    const store = stores.find((s) => s.tabIds.includes(tab.id));
    const query = store ? { domain, storeId: store.id } : { domain };
    const cookies = await chrome.cookies.getAll(query);
    if (!cookies.length) throw new Error(`no cookies for ${domain}`);
    const reply = await chrome.runtime.sendNativeMessage(HOST, { domain, cookies });
    if (!reply || !reply.ok) throw new Error((reply && reply.error) || "no reply from host");
    badge(tab.id, String(reply.count), "#2e7d32");
    chrome.action.setTitle({ tabId: tab.id, title: `Copied ${reply.count} cookies for ${domain}` });
  } catch (err) {
    console.error("cookie-jar:", err);
    badge(tab.id, "ERR", "#c62828");
    chrome.action.setTitle({ tabId: tab.id, title: `Copy to jar failed: ${err.message}` });
  }
});
