// SPDX-License-Identifier: MPL-2.0
export { default as ShellFrame } from './ShellFrame.svelte'
export { default as ShellIcon } from './ShellIcon.svelte'
export { default as Titlebar } from './Titlebar.svelte'
export { default as TitlebarMenu } from './TitlebarMenu.svelte'
export { default as WindowControls } from './WindowControls.svelte'

export {
  SHELL_APPEARANCE_OPTIONS,
  createShortcutGuard,
  formatShortcut,
  isInteractiveTarget,
  isThemePreference,
  resolveAccountLabel,
  resolveShortcutAction,
  shouldStartWindowDrag
} from './types'
export type {
  AccountStatus,
  AppearanceOption,
  ChromeMode,
  MenuVariant,
  ResolvedTheme,
  ShellCommandAvailability,
  ShellCommandCallbacks,
  ShellFrameProps,
  ShellIconName,
  ShellMenuAction,
  ShellMenuCommand,
  ShellPlatform,
  ShellThemeCommand,
  ShellWindowState,
  ShortcutGuard,
  ShortcutSource,
  ThemePreference,
  TitlebarMenuProps,
  TitlebarProps,
  WindowControlCallbacks,
  WindowControlsProps
} from './types'
