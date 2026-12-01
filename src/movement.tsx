import { useEffect, useState } from "react";

const key = "share-pet-movement-v1";
type Movement = { enabled: boolean; seconds: number; random: boolean; asleep: boolean; resting: boolean };
const defaults: Movement = { enabled: true, seconds: 20, random: true, asleep: false, resting: false };

function read(): Movement {
  try {
    const value = JSON.parse(localStorage.getItem(key) ?? "null") as Movement | null;
    if (value && Number.isInteger(value.seconds) && value.seconds >= 1 && value.seconds <= 86399 &&
        [value.enabled, value.random, value.asleep, value.resting].every(flag => typeof flag === "boolean")) return value;
  } catch { /* The desktop can still use its default if storage is unavailable. */ }
  return defaults;
}

export function useMovement() {
  const [movement, setMovement] = useState(read);
  const [error, setError] = useState("");
  useEffect(() => {
    const changed = (event: StorageEvent) => {
      if (event.key === key || event.key === null) setMovement(read());
    };
    window.addEventListener("storage", changed);
    return () => window.removeEventListener("storage", changed);
  }, []);
  function save(value: Movement) {
    try {
      localStorage.setItem(key, JSON.stringify(value));
      setMovement(value);
      setError("");
    } catch { setError("无法保存自动移动设置。"); }
  }
  return { movement, save, error };
}

export function MovementPanel({ movement, save, error }: ReturnType<typeof useMovement>) {
  const [seconds, setSeconds] = useState(String(movement.seconds));
  return <details className="quota-panel">
    <summary>自动移动</summary>
    <label><input className="rotation-switch" type="checkbox" checked={movement.enabled}
      onChange={e => save({ ...movement, enabled: e.target.checked })} /> 启用自动移动</label>
    <form className="controls rotation-time" onSubmit={event => {
      event.preventDefault();
      const value = Number(seconds);
      if (Number.isInteger(value) && value >= 1 && value <= 86399) save({ ...movement, seconds: value });
    }}>
      <label>间隔（秒）<input type="number" min="1" max="86399" required value={seconds}
        onChange={e => setSeconds(e.target.value)} /></label>
      <button>保存间隔</button>
    </form>
    <label>计时方式<select value={movement.random ? "random" : "fixed"}
      onChange={e => save({ ...movement, random: e.target.value === "random" })}>
      <option value="fixed">每隔设定时间移动一次</option>
      <option value="random">超过设定时间后随机移动</option>
    </select></label>
    {movement.random && <p>每次等待 {movement.seconds + 1}–{movement.seconds * 2} 秒。</p>}
    <label><input className="rotation-switch" type="checkbox" checked={movement.asleep}
      onChange={e => save({ ...movement, asleep: e.target.checked })} /> 睡觉时也移动</label>
    <label><input className="rotation-switch" type="checkbox" checked={movement.resting}
      onChange={e => save({ ...movement, resting: e.target.checked })} /> 定时休息时也移动</label>
    {error && <p role="status">{error}</p>}
  </details>;
}
