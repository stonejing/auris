import { useEffect, useState } from "react";
import { api, type Listening } from "./api";
import { localDay } from "./engine";

/** A day counts towards a streak with at least this much listening. */
const STREAK_MIN_S = 60;
const GOALS = [10, 15, 20, 30, 45, 60, 90, 120];
const WEEKDAYS = ["日", "一", "二", "三", "四", "五", "六"];
/** Listening is added once a minute; the card follows along. */
const REFRESH_MS = 60_000;

function shiftDay(day: string, by: number): string {
  const [y, m, d] = day.split("-").map(Number);
  return localDay(new Date(y, m - 1, d + by));
}

function minutes(seconds: number): number {
  return Math.floor(seconds / 60);
}

/** A running total: minutes under an hour, then hours. */
function totalTime(seconds: number): string {
  if (seconds < 3600) return `${Math.max(1, minutes(seconds))} 分钟`;
  const h = seconds / 3600;
  return `${h < 10 ? h.toFixed(1).replace(/\.0$/, "") : Math.round(h)} 小时`;
}

/**
 * Today's listening against a daily goal, the run of days in a row, the last
 * week and the totals: the small reasons to come back tomorrow.
 */
export function ListeningCard() {
  const [data, setData] = useState<Listening | null>(null);
  const [editing, setEditing] = useState(false);

  useEffect(() => {
    let cancelled = false;
    const load = () => api.listening().then((d) => !cancelled && setData(d), () => undefined);
    load();
    const id = window.setInterval(load, REFRESH_MS);
    const onFocus = () => load();
    window.addEventListener("focus", onFocus);
    return () => {
      cancelled = true;
      window.clearInterval(id);
      window.removeEventListener("focus", onFocus);
    };
  }, []);

  if (!data) return null;
  const byDay = new Map(data.days.map((d) => [d.day, d.seconds]));
  const total = data.days.reduce((n, d) => n + d.seconds, 0);
  // Nothing listened yet: no card of zeros, just the shelf.
  if (total === 0) return null;

  const today = localDay();
  const todayS = byDay.get(today) ?? 0;
  const goalS = data.goal_minutes * 60;
  const done = todayS >= goalS;

  // Days in a row ending today, or yesterday while today is still to come.
  let streak = 0;
  let day = (byDay.get(today) ?? 0) >= STREAK_MIN_S ? today : shiftDay(today, -1);
  while ((byDay.get(day) ?? 0) >= STREAK_MIN_S) {
    streak++;
    day = shiftDay(day, -1);
  }

  const week = Array.from({ length: 7 }, (_, i) => {
    const d = shiftDay(today, i - 6);
    const [y, m, dd] = d.split("-").map(Number);
    return { day: d, seconds: byDay.get(d) ?? 0, label: i === 6 ? "今" : WEEKDAYS[new Date(y, m - 1, dd).getDay()] };
  });
  const top = Math.max(goalS, ...week.map((w) => w.seconds));

  const setGoal = (m: number) => {
    setEditing(false);
    setData({ ...data, goal_minutes: m });
    api.setListeningGoal(m).catch(() => undefined);
  };

  const ring = 2 * Math.PI * 34;
  const share = Math.min(1, todayS / goalS);

  return (
    <section className="listen-card">
      <svg className="listen-ring" viewBox="0 0 80 80" aria-hidden="true">
        <circle cx="40" cy="40" r="34" className="track" />
        <circle
          cx="40"
          cy="40"
          r="34"
          className={done ? "fill done" : "fill"}
          strokeDasharray={`${share * ring} ${ring}`}
          transform="rotate(-90 40 40)"
        />
        <text x="40" y="38" className="big">
          {minutes(todayS)}
        </text>
        <text x="40" y="54" className="unit">
          / {data.goal_minutes} 分钟
        </text>
      </svg>

      <div className="listen-text">
        <div className="listen-head">
          {done
            ? "今天的目标完成了"
            : todayS === 0
              ? `今天还没听，听 ${data.goal_minutes} 分钟就完成目标`
              : `今天听了 ${minutes(todayS)} 分钟，再听 ${Math.max(1, Math.ceil((goalS - todayS) / 60))} 分钟完成目标`}
        </div>
        <div className="muted small">
          {streak > 0 && <span className="streak">连续 {streak} 天</span>}
          {streak > 0 && " · "}累计 {totalTime(total)}{data.finished > 0 && ` · 听完 ${data.finished} 本`}
        </div>
        <div className="goal">
          {editing ? (
            <select autoFocus value={data.goal_minutes} onChange={(e) => setGoal(Number(e.target.value))} onBlur={() => setEditing(false)}>
              {GOALS.map((g) => (
                <option key={g} value={g}>
                  每天 {g} 分钟
                </option>
              ))}
            </select>
          ) : (
            <button className="link small" onClick={() => setEditing(true)}>
              每天目标 {data.goal_minutes} 分钟 · 修改
            </button>
          )}
        </div>
      </div>

      <div className="listen-week" aria-label="最近七天">
        {week.map((w) => (
          <div key={w.day} className="listen-day" title={`${w.day}：${minutes(w.seconds)} 分钟`}>
            <div className="listen-bar">
              <div
                className={w.seconds >= goalS ? "done" : ""}
                style={{ height: `${top > 0 ? Math.max(w.seconds > 0 ? 4 : 0, (w.seconds / top) * 100) : 0}%` }}
              />
            </div>
            <span className={w.day === today ? "today" : ""}>{w.label}</span>
          </div>
        ))}
      </div>
    </section>
  );
}
