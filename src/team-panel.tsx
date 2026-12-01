import { useEffect, useId, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { names, type Provider } from "./quota-panel";

type TeamRow = { slot: number; name: string; provider: Provider | null; hidden: boolean; size: number };

function SizeSlider({ pet, disabled, onError }: { pet: TeamRow; disabled: boolean; onError: (message: string) => void }) {
  const id = useId();
  const [size, setSize] = useState(pet.size);
  const pending = useRef<number | null>(null);
  const saving = useRef(false);
  useEffect(() => { if (!saving.current) setSize(pet.size); }, [pet.size]);
  const maximum = Math.max(pet.size, Math.min(65535, screen.availWidth - 24, screen.availHeight - 128));

  async function apply(value: number) {
    setSize(value);
    pending.current = value;
    if (saving.current) return;
    saving.current = true;
    onError("");
    try {
      while (pending.current !== null) {
        const next = pending.current;
        pending.current = null;
        await invoke("team_resize", { slot: pet.slot, size: next });
      }
    } catch (error) {
      pending.current = null;
      setSize(pet.size);
      onError(String(error));
    } finally { saving.current = false; }
  }

  return <div className="pet-size">
    <label htmlFor={id}>显示大小</label>
    <input id={id} type="range" min="1" max={maximum} value={size} aria-valuetext={size + " 像素"}
      disabled={disabled} onChange={e => void apply(e.target.valueAsNumber)} />
    <output htmlFor={id}>{size} px</output>
  </div>;
}

export function TeamPanel() {
  const [pets, setPets] = useState<TeamRow[]>([]);
  const [provider, setProvider] = useState<Provider | null>(null);
  const [removing, setRemoving] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let active = true;
    let latest = 0;
    async function refresh() {
      const id = ++latest;
      try {
        const rows = await invoke<TeamRow[]>("team_report");
        if (active && id === latest) setPets(rows);
      } catch (failure) {
        if (active && id === latest) setError(String(failure));
      }
    }
    const listener = listen("desk-changed", () => { void refresh(); });
    void listener.then(() => { if (active) return refresh(); }).catch(failure => { if (active) setError(String(failure)); });
    return () => { active = false; void listener.then(off => off()).catch(() => {}); };
  }, []);

  async function execute(command: string, argument: Record<string, unknown>) {
    setBusy(true);
    setError("");
    try {
      await invoke(command, argument);
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusy(false);
    }
  }

  function update(pet: TeamRow, nextProvider: Provider | null, hidden: boolean) {
    void execute("team_set", { slot: pet.slot, entry: { provider: nextProvider, hidden } });
  }

  return <details className="quota-panel team-panel">
    <summary>桌宠小队{pets.length ? `（${pets.length}/6）` : ""}</summary>
    <div className="quota-actions">
      <label>新桌宠额度绑定<select disabled={busy || pets.length >= 6} value={provider ?? ""}
        onChange={e => setProvider((e.target.value || null) as Provider | null)}>
        <option value="">跟随主厂商</option>
        {(Object.keys(names) as Provider[]).map(id => <option key={id} value={id}>{names[id]}</option>)}
      </select></label>
      <button disabled={busy || pets.length === 0 || pets.length >= 6}
        onClick={() => void execute("team_add", { provider })}>添加桌宠</button>
    </div>
    {pets.map(pet => <section className="quota-account" key={pet.slot}>
      <h3>{pet.name}{pet.slot === 0 && <small> · 主宠</small>}</h3>
      <div className="quota-actions">
        <label>额度绑定<select aria-label={pet.name + "额度绑定"} disabled={busy} value={pet.provider ?? ""}
          onChange={e => update(pet, (e.target.value || null) as Provider | null, pet.hidden)}>
          <option value="">跟随主厂商</option>
          {(Object.keys(names) as Provider[]).map(id => <option key={id} value={id}>{names[id]}</option>)}
        </select></label>
        <button disabled={busy} onClick={() => update(pet, pet.provider, !pet.hidden)}>{pet.hidden ? "显示" : "隐藏"}</button>
        <button disabled={busy} onClick={() => void execute("team_recall", { slot: pet.slot })}>召回</button>
        {pet.slot !== 0 && <button className="danger" disabled={busy}
          aria-label={`删除 ${pet.name}`} onClick={() => setRemoving(pet.slot)}>删除</button>}
      </div>
      <SizeSlider pet={pet} disabled={busy} onError={setError} />
      {removing === pet.slot && <>
        <p>删除「{pet.name}」？</p>
        <div className="controls">
          <button onClick={() => setRemoving(null)}>取消</button>
          <button className="danger" disabled={busy} onClick={() => {
            setRemoving(null);
            void execute("team_remove", { slot: pet.slot });
          }}>确认删除</button>
        </div>
      </>}
    </section>)}
    {error && <p role="status">{error}</p>}
  </details>;
}
