import type { Lang, SettingsView } from "./api";
import { Icon } from "./icons";

const LANG_LABEL: Record<Lang, string> = { zh: "中文", en: "English", ja: "日本語" };

export function SettingsPanel({
  settings,
  onChange,
  onClose,
}: {
  settings: SettingsView;
  onChange: (patch: Partial<SettingsView["settings"]>) => void;
  onClose: () => void;
}) {
  const key = (l: Lang) => `voice_${l}` as const;
  return (
    <div className="panel" role="dialog" aria-label="声音与语速">
      <div className="panel-head">
        <strong>声音与语速</strong>
        <button className="icon-btn" onClick={onClose} aria-label="关闭">
          <Icon name="close" />
        </button>
      </div>
      {(["zh", "en", "ja"] as Lang[]).map((l) => {
        const voices = settings.voices.filter((v) => v.lang === l);
        if (voices.length === 0) return null;
        return (
          <label key={l} className="field">
            <span>{LANG_LABEL[l]}</span>
            <select
              value={settings.settings[key(l)] ?? settings.defaults[l]}
              onChange={(e) => onChange({ [key(l)]: e.target.value })}
            >
              {voices.map((v) => (
                <option key={v.id} value={v.id}>
                  {v.name}
                </option>
              ))}
            </select>
          </label>
        );
      })}
      <label className="field">
        <span>语速 {settings.settings.rate.toFixed(1)}×</span>
        <input
          type="range"
          min={0.5}
          max={3}
          step={0.1}
          value={settings.settings.rate}
          onChange={(e) => onChange({ rate: Number(e.target.value) })}
        />
      </label>
      <p className="muted small">每句话按其语言自动选择声音。配置 Azure 密钥后可使用更自然的神经语音。</p>
    </div>
  );
}
