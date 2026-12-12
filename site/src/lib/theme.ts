export type ColorMode = 'dark' | 'light' | 'system';

export type ThemeId =
  | 'brass-noir'
  | 'complock'
  | 'cursed-jade'
  | 'statlocker'
  | 'deadchaps';

export const MODE_STORAGE_KEY = 'shiv-site-mode';
export const THEME_STORAGE_KEY = 'shiv-site-theme';
export const THEME_SYNC_EVENT = 'shiv:appearance-change';

export interface ThemeOption {
  id: ThemeId;
  label: string;
  accentHex: string;
}

export const THEME_OPTIONS: ThemeOption[] = [
  { id: 'brass-noir', label: 'Brass Noir', accentHex: '#C9A44C' },
  { id: 'complock', label: 'CompLock', accentHex: '#38BDF8' },
  { id: 'cursed-jade', label: 'Cursed Jade', accentHex: '#2DD4BF' },
  { id: 'statlocker', label: 'Statlocker', accentHex: '#69E799' },
  { id: 'deadchaps', label: 'Deadchaps', accentHex: '#9D74F7' },
];

export function resolveEffectiveMode(mode: ColorMode): 'dark' | 'light' {
  if (mode === 'light' || mode === 'dark') {
    return mode;
  }
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
  }
  return 'dark';
}

export function applyColorMode(mode: ColorMode): void {
  if (typeof document !== 'undefined') {
    document.documentElement.dataset.mode = resolveEffectiveMode(mode);
  }
  try {
    if (mode === 'system') {
      localStorage.removeItem(MODE_STORAGE_KEY);
    } else {
      localStorage.setItem(MODE_STORAGE_KEY, mode);
    }
  } catch {
    // Storage may be disabled in private browsing
  }
  if (typeof window !== 'undefined') {
    window.dispatchEvent(new CustomEvent(THEME_SYNC_EVENT, { detail: { mode } }));
  }
}

export function setDocumentTheme(theme: ThemeId): void {
  if (typeof document !== 'undefined') {
    if (theme === 'brass-noir') {
      delete document.documentElement.dataset.theme;
    } else {
      document.documentElement.dataset.theme = theme;
    }
  }
}

export function applyThemeId(theme: ThemeId): void {
  setDocumentTheme(theme);
  try {
    if (theme === 'brass-noir') {
      localStorage.removeItem(THEME_STORAGE_KEY);
    } else {
      localStorage.setItem(THEME_STORAGE_KEY, theme);
    }
  } catch {
    // Storage may be disabled in private browsing
  }
  if (typeof window !== 'undefined') {
    window.dispatchEvent(new CustomEvent(THEME_SYNC_EVENT, { detail: { theme } }));
  }
}

export function readStoredMode(): ColorMode {
  try {
    const val = localStorage.getItem(MODE_STORAGE_KEY);
    if (val === 'light' || val === 'dark') {
      return val;
    }
  } catch {
    // Keep system default
  }
  return 'system';
}

export function readStoredTheme(): ThemeId {
  try {
    const val = localStorage.getItem(THEME_STORAGE_KEY);
    if (
      val === 'brass-noir' ||
      val === 'complock' ||
      val === 'cursed-jade' ||
      val === 'statlocker' ||
      val === 'deadchaps'
    ) {
      return val;
    }
  } catch {
    // Keep brass-noir default
  }
  return 'brass-noir';
}
