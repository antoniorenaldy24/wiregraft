/**
 * Ceramic Light / Obsidian Dark switch. Two toggle buttons (aria-pressed); the state is in React memory only
 * (see `useTheme`). The ribbon variant shows names; the spine variant is icon-only with accessible names.
 */
import type { Theme } from "../app/useTheme";
import { T } from "../strings";

const OPTIONS: readonly { readonly key: Theme; readonly icon: string; readonly short: string; readonly long: string }[] = [
  { key: "ceramic", icon: "☀", short: T.themeCeramic, long: T.themeCeramicLong },
  { key: "obsidian", icon: "☾", short: T.themeObsidian, long: T.themeObsidianLong },
];

export function ThemeSwitch({ theme, onTheme, variant }: { readonly theme: Theme; readonly onTheme: (t: Theme) => void; readonly variant: "ribbon" | "spine" }) {
  const iconOnly = variant === "spine";
  return (
    <div className={`theme-switch theme-switch--${variant}`} role="group" aria-label={T.themeLabel}>
      {OPTIONS.map((o) => (
        <button
          key={o.key}
          type="button"
          className="theme-option"
          aria-pressed={theme === o.key}
          aria-label={iconOnly ? o.long : undefined}
          title={o.long}
          onClick={() => {
            onTheme(o.key);
          }}
        >
          <span aria-hidden="true">{o.icon}</span>
          {iconOnly ? null : <> {o.short}</>}
        </button>
      ))}
    </div>
  );
}
