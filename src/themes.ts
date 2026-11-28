// Built-in themes. Each maps the app's design tokens to colors. `scheme` tells
// the OS whether form controls should render light or dark.

export interface ThemeVars {
  bg: string;
  panel: string;
  panel2: string;
  line: string;
  text: string;
  muted: string;
  accent: string;
  accentText: string;
  error: string;
}

export interface Theme {
  id: string;
  name: string;
  scheme: "dark" | "light";
  vars: ThemeVars;
}

/** CSS custom-property name for each token. */
export const TOKEN_VARS: Record<keyof ThemeVars, string> = {
  bg: "--bg",
  panel: "--panel",
  panel2: "--panel-2",
  line: "--line",
  text: "--text",
  muted: "--muted",
  accent: "--accent",
  accentText: "--accent-text",
  error: "--error",
};

const t = (
  id: string,
  name: string,
  scheme: "dark" | "light",
  bg: string, panel: string, panel2: string, line: string,
  text: string, muted: string, accent: string, accentText: string, error: string,
): Theme => ({ id, name, scheme, vars: { bg, panel, panel2, line, text, muted, accent, accentText, error } });

export const BUILTIN_THEMES: Theme[] = [
  t("ember", "Ember", "dark", "#0f121a", "#161a25", "#1d2230", "#262c3c", "#e8eaf0", "#8a91a5", "#ff7a45", "#1a0d06", "#ff6b6b"),
  t("midnight", "Midnight", "dark", "#0d1117", "#161b22", "#1c2230", "#2a3140", "#e6edf3", "#8b949e", "#4493f8", "#06121f", "#f85149"),
  t("obsidian", "Obsidian", "dark", "#0a0a0b", "#141416", "#1d1d20", "#2a2a2e", "#ededf0", "#8a8a92", "#a78bfa", "#120a24", "#f87171"),
  t("nord", "Nord", "dark", "#2e3440", "#3b4252", "#434c5e", "#4c566a", "#eceff4", "#a6adbb", "#88c0d0", "#0b2026", "#bf616a"),
  t("dracula", "Dracula", "dark", "#282a36", "#343746", "#424458", "#4b4e65", "#f8f8f2", "#a2a4b5", "#bd93f9", "#1a0f2e", "#ff5555"),
  t("tokyonight", "Tokyo Night", "dark", "#1a1b26", "#24283b", "#2f3449", "#3b4261", "#c0caf5", "#7f87b3", "#7aa2f7", "#0a1020", "#f7768e"),
  t("mocha", "Catppuccin Mocha", "dark", "#1e1e2e", "#282839", "#313244", "#45475a", "#cdd6f4", "#9399b2", "#89b4fa", "#10131f", "#f38ba8"),
  t("macchiato", "Catppuccin Macchiato", "dark", "#24273a", "#2e314a", "#363a54", "#494d64", "#cad3f5", "#939ab7", "#8aadf4", "#0f1320", "#ed8796"),
  t("rosepine", "Rosé Pine", "dark", "#191724", "#1f1d2e", "#26233a", "#403d52", "#e0def4", "#908caa", "#ebbcba", "#2a1a1a", "#eb6f92"),
  t("gruvbox", "Gruvbox", "dark", "#282828", "#32302f", "#3c3836", "#504945", "#ebdbb2", "#a89984", "#fabd2f", "#231f0a", "#fb4934"),
  t("solarizeddark", "Solarized Dark", "dark", "#002b36", "#073642", "#0a4652", "#135e6b", "#eee8d5", "#93a1a1", "#268bd2", "#001016", "#dc322f"),
  t("onedark", "One Dark", "dark", "#282c34", "#2f343f", "#3a3f4b", "#474d57", "#abb2bf", "#7f8795", "#61afef", "#08161f", "#e06c75"),
  t("monokai", "Monokai", "dark", "#272822", "#32332b", "#3c3d34", "#4c4d44", "#f8f8f2", "#a6a692", "#a6e22e", "#13200a", "#f92672"),
  t("synthwave", "Synthwave", "dark", "#241b2f", "#2d2140", "#3a2a52", "#4a3568", "#f6f0ff", "#b39ddb", "#ff6ac1", "#2a0a1f", "#fe4450"),
  t("cyberpunk", "Cyberpunk", "dark", "#0b0f14", "#111820", "#17212c", "#22303d", "#e6faff", "#6fb3c9", "#00e5ff", "#001418", "#ff3b6b"),
  t("matrix", "Matrix", "dark", "#000800", "#04140a", "#071e0e", "#0c3318", "#b9ffcf", "#4fae75", "#39ff14", "#031a07", "#ff5555"),
  t("forest", "Forest", "dark", "#0f1a14", "#16241c", "#1d2f24", "#294234", "#e4f0e8", "#8aa897", "#52c98c", "#07160e", "#e5705f"),
  t("ocean", "Ocean", "dark", "#0a1620", "#102230", "#162d3e", "#22435a", "#e2f0f8", "#89a9bd", "#2bc4d8", "#04141a", "#ff6b6b"),
  t("crimson", "Crimson", "dark", "#160d10", "#221318", "#2d1a20", "#3f262d", "#f6e9ec", "#b5929b", "#e23b5a", "#2a0810", "#ff6b6b"),
  t("royal", "Royal", "dark", "#120f1f", "#1b1630", "#241d40", "#352a5a", "#ece8ff", "#9a90c4", "#8b5cf6", "#120a24", "#f472b6"),
  t("sakura", "Sakura", "dark", "#1a1418", "#261a22", "#31222c", "#45303c", "#fbeef4", "#c39ab0", "#ff8fb3", "#2a0f1b", "#ff6b8a"),
  t("coffee", "Coffee", "dark", "#1a1512", "#261e18", "#322820", "#463729", "#f0e8de", "#b39d88", "#c08457", "#1f1209", "#e07a5f"),
  t("slatelight", "Slate Light", "light", "#f4f6fa", "#ffffff", "#eef1f6", "#d8dee9", "#1d2733", "#5b6676", "#2f6feb", "#ffffff", "#d1343b"),
  t("paper", "Paper", "light", "#f6f1e7", "#fffdf8", "#efe7d8", "#ddd2bd", "#2b2419", "#6e6350", "#b5622a", "#fff7f0", "#c0392b"),
  t("nordlight", "Nord Light", "light", "#eceff4", "#ffffff", "#e5e9f0", "#d8dee9", "#2e3440", "#60697b", "#5e81ac", "#ffffff", "#bf616a"),
  t("solarizedlight", "Solarized Light", "light", "#fdf6e3", "#fffbf0", "#eee8d5", "#ddd6c1", "#073642", "#657b83", "#268bd2", "#ffffff", "#dc322f"),
  t("contrast", "High Contrast", "dark", "#000000", "#0a0a0a", "#141414", "#333333", "#ffffff", "#c0c0c0", "#ffe600", "#000000", "#ff5252"),
  t("mono", "Mono", "dark", "#121212", "#1c1c1c", "#262626", "#383838", "#f0f0f0", "#9a9a9a", "#e0e0e0", "#121212", "#ff6b6b"),
  t("vaporwave", "Vaporwave", "dark", "#1b1035", "#271748", "#33205c", "#452d78", "#f3e9ff", "#b49bd8", "#ff71ce", "#2a0a22", "#ff5577"),
  t("goldluxe", "Gold Luxe", "dark", "#0c0b08", "#15130d", "#1e1b11", "#2e2917", "#f3ecd9", "#b3a579", "#d4af37", "#1a1403", "#e06d5f"),
];
