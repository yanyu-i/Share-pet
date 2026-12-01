const get = id => document.getElementById(id);
const hex = /^[0-9a-f]{64}$/i;

function httpsLink(text) {
  if (!text || text.length > 2048) return null;
  try {
    const url = new URL(text);
    if (url.protocol === "https:" && !url.username && !url.password) return url.href;
  } catch {}
  return null;
}

const params = new URLSearchParams(location.hash.slice(1));
const incoming = httpsLink(params.get("pack"));
const sha256 = params.get("sha256");
const installer = httpsLink(params.get("installer"));
if (incoming && sha256 && hex.test(sha256)) {
  get("pack").href = incoming;
  get("open").href = "pet://import?sha256=" + sha256.toLowerCase();
  get("digest").textContent = sha256.toLowerCase();
  if (installer) {
    get("installer").href = installer;
    get("install-note").hidden = false;
  }
  get("receive").hidden = false;
} else {
  get("create").hidden = false;
  if (location.hash) get("problem").textContent = "这个分享链接缺少有效的包地址或校验和。";
}

get("builder").addEventListener("submit", e => {
  e.preventDefault();
  const pack = httpsLink(get("pack-url").value.trim());
  const sha256 = get("sha").value.trim().toLowerCase();
  const installerInput = get("installer-url").value.trim();
  const installer = httpsLink(installerInput);
  if (!pack || !hex.test(sha256) || (installerInput && !installer)) {
    get("result").hidden = true;
    get("problem").textContent = "请填写 HTTPS 地址和 64 位十六进制校验和。";
    return;
  }
  const payload = new URLSearchParams({ pack, sha256 });
  if (installer) payload.set("installer", installer);
  const address = new URL(location.href);
  address.hash = payload.toString();
  get("share-url").value = address.href;
  get("problem").textContent = "";
  get("result").hidden = false;
  get("share-url").select();
});
