/* 窗口尺寸预设：总览用小窗，设置页高度与左侧菜单栏齐平，工具页用大窗 */
import { getCurrentWindow } from "@tauri-apps/api/window";
import { LogicalSize } from "@tauri-apps/api/dpi";
import { isTauri } from "./api";

const PRESETS = {
  small: { width: 540, height: 400 },
  settings: { width: 700, height: 400 },
  large: { width: 880, height: 600 },
} as const;

export type WindowPreset = keyof typeof PRESETS;

let current: WindowPreset | null = null;
let seq = 0;

export async function applyWindowPreset(preset: WindowPreset): Promise<void> {
  if (!isTauri() || current === preset) return;
  current = preset;
  const my = ++seq;
  const size = PRESETS[preset];
  try {
    const win = getCurrentWindow();
    await win.setSize(new LogicalSize(size.width, size.height));
    if (my !== seq) return;
    await win.center();
  } catch {
    if (my === seq) current = null;
  }
}
