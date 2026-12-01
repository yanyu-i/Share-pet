import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { names, type Provider } from "./quota-panel";

export function ShareWizard({ providers, done }: { providers: Provider[]; done: () => void }) {
  const [index, setIndex] = useState(0);
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const provider = providers[index];

  function next() {
    setKey("");
    setError("");
    if (index + 1 === providers.length) done();
    else setIndex(index + 1);
  }

  return <section className="quota-panel" aria-label="连接额度">
    <h2>连接自己的额度</h2>
    <p>小队已安装。可现在连接，也可先使用纯陪伴模式。</p>
    <form className="quota-connect" onSubmit={async e => {
      e.preventDefault();
      const entered = key;
      setKey("");
      setBusy(true);
      setError("");
      try {
        await invoke("quota_connect", { provider, key: entered });
        next();
      } catch (failure) {
        setError(String(failure));
      } finally {
        setBusy(false);
      }
    }}>
      <label>{names[provider]} 普通 API Key（{index + 1}/{providers.length}）
        <input type="password" autoComplete="off" spellCheck={false} required maxLength={520}
          value={key} disabled={busy} onChange={e => setKey(e.target.value)} />
      </label>
      <button className="primary" disabled={busy || !key.trim()}>验证并继续</button>
    </form>
    {error && <p role="alert">{error}</p>}
    <div className="controls">
      <button disabled={busy} onClick={next}>跳过这一项</button>
      <button disabled={busy} onClick={done}>跳过剩余</button>
    </div>
  </section>;
}
