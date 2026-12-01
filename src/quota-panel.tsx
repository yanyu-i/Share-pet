import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export const names = {
  deep_seek: "DeepSeek",
  kimi_cn: "Kimi 国内站",
  kimi_global: "Kimi 国际站",
  open_router: "OpenRouter",
};
export type Provider = keyof typeof names;
type Balance = {
  currency: string; available: number | null; cash: number | null; gift: number | null;
  limit: number | null; used: number | null;
};
type Sample = { balances: Balance[]; available: boolean | null; depleted: boolean };
type Row = {
  provider: Provider; label: string; configured: boolean; busy: boolean;
  status: "unknown" | "stale" | "fresh"; sample: Sample | null; observed: number | null;
  error: string | null; health: number | null;
};
type Preferences = { primary: Provider | null; references: Partial<Record<Provider, Record<string, number>>> };
type Report = { rows: Row[]; preferences: Preferences };

const number = new Intl.NumberFormat("zh-CN", { maximumFractionDigits: 4 });

export function QuotaPanel() {
  const [report, setReport] = useState<Report | null>(null);
  const [provider, setProvider] = useState<Provider>("deep_seek");
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");

  useEffect(() => {
    let alive = true;
    let serial = 0;
    async function refresh() {
      const id = ++serial;
      try {
        const next = await invoke<Report>("quota_report");
        if (alive && serial === id) setReport(next);
      } catch (error) {
        if (alive && serial === id) setNotice(String(error));
      }
    }
    const listener = listen("quota-changed", () => { void refresh(); });
    void listener.then(() => { if (alive) return refresh(); }).catch(error => { if (alive) setNotice(String(error)); });
    return () => { alive = false; void listener.then(off => off()).catch(() => {}); };
  }, []);

  async function execute(command: string, args?: Record<string, unknown>, done?: string) {
    setBusy(true);
    setNotice("");
    try {
      await invoke(command, args);
      if (done) setNotice(done);
    } catch (error) {
      setNotice(String(error));
    } finally {
      setBusy(false);
    }
  }

  function setReference(row: Row, currency: string, text: string) {
    if (!report) return;
    const values = { ...report.preferences.references[row.provider] };
    if (text) {
      const value = Number(text);
      if (!Number.isFinite(value) || value <= 0) {
        setNotice("参考额度须大于 0。");
        return;
      }
      values[currency] = value;
    } else {
      delete values[currency];
    }
    const references = { ...report.preferences.references, [row.provider]: values };
    void execute("quota_preferences", { preferences: { ...report.preferences, references } }, "参考额度已保存。");
  }

  const connected = report?.rows.filter(row => row.configured) ?? [];
  return <details className="quota-panel" open>
    <summary>API 额度</summary>
    {report && <>
      {connected.length > 0 && <div className="quota-actions">
        <label>主厂商 <select disabled={busy} value={connected.some(row => row.provider === report.preferences.primary) ? report.preferences.primary ?? "" : ""}
          onChange={e => void execute("quota_preferences", { preferences: {
            ...report.preferences, primary: e.target.value || null,
          } })}>
          <option value="">自动</option>
          {connected.map(row => <option key={row.provider} value={row.provider}>{row.label}</option>)}
        </select></label>
        <button disabled={busy} onClick={() => void execute("quota_refresh")}>刷新额度</button>
      </div>}
      {connected.map(row => <section className="quota-account" key={row.provider}>
        <h3>{row.label} {row.sample?.depleted && row.status === "fresh" && <small>已耗尽</small>}</h3>
        <p>{row.status === "unknown" ? "未取得额度" : row.status === "stale" ? "数据已过期" : "已同步"}
          {row.observed !== null && <> · <time dateTime={new Date(row.observed * 1000).toISOString()}>
            {new Date(row.observed * 1000).toLocaleTimeString("zh-CN")}
          </time></>}
          {row.health !== null && <> · 健康度 {number.format(100 * row.health)}%</>}</p>
        {row.error && <p>{row.error}</p>}
        <ul>
          {row.sample?.balances.map(balance => <li key={balance.currency}>
            {balance.available === null ? balance.used === null ? null : `已用 ${number.format(balance.used)} ${balance.currency} · 未设 Key 限额`
              : `${row.provider === "open_router" ? "本 Key 剩余" : "可用"} ${number.format(balance.available)} ${balance.currency}`}
            {balance.cash !== null && <> · 现金 {number.format(balance.cash)}</>}
            {balance.gift !== null && <> · 赠金 {number.format(balance.gift)}</>}
            {balance.limit !== null && <> · Key 限额 {number.format(balance.limit)}</>}
            {row.provider !== "open_router" && <form className="quota-reference" onSubmit={e => {
              e.preventDefault();
              setReference(row, balance.currency, String(new FormData(e.currentTarget).get("reference") ?? ""));
            }}>
              <label>{balance.currency} 参考额度 <input name="reference" type="number" min="0" max="1000000000000" step="any"
                defaultValue={report.preferences.references[row.provider]?.[balance.currency] ?? ""} /></label>
              <button disabled={busy}>保存</button>
            </form>}
          </li>)}
        </ul>
        <button disabled={busy || row.busy} onClick={() => void execute("quota_disconnect", { provider: row.provider }, "已断开连接。")}>断开 {row.label}</button>
      </section>)}
    </>}
    {report && connected.length === 0 && <p>添加 API Key 后，额度变化会同步到桌宠。</p>}
    <form className="quota-connect" onSubmit={e => {
      e.preventDefault();
      const value = key;
      setKey("");
      void execute("quota_connect", { provider, key: value }, "厂商已验证，Key 已存入 Windows 凭据。");
    }}>
      <label>厂商 <select value={provider} disabled={busy} onChange={e => setProvider(e.target.value as Provider)}>
        {(Object.keys(names) as Provider[]).map(id => <option key={id} value={id}>{names[id]}</option>)}
      </select></label>
      <label>API Key <input value={key} onChange={e => setKey(e.target.value)} type="password" maxLength={520}
        autoComplete="off" spellCheck={false} required disabled={busy} /></label>
      <button disabled={busy || !key.trim()}>验证并连接</button>
    </form>
    {notice && <p role="status">{notice}</p>}
  </details>;
}
