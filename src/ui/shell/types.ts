// SPDX-License-Identifier: MPL-2.0
import type { Snippet } from 'svelte'

export type ThemePreference = 'system' | 'light' | 'dark'
export type ResolvedTheme = 'light' | 'dark'
export type ShellPlatform = 'windows' | 'linux' | 'macos' | 'unknown'
export type ChromeMode = 'custom' | 'native'
export type MenuVariant = 'menu' | 'menubar'

export type ShellIconName =
  | 'menu'
  | 'chevron-down'
  | 'chevron-right'
  | 'plus'
  | 'import'
  | 'search'
  | 'activity'
  | 'appearance'
  | 'check'
  | 'account'
  | 'minimize'
  | 'maximize'
  | 'restore'
  | 'close'

export type ShellMenuCommand =
  | 'new-profile'
  | 'import-pack'
  | 'focus-search'
  | 'show-activity'
  | 'close-window'

export type ShellThemeCommand = `theme-${ThemePreference}`
export type ShellMenuAction = ShellMenuCommand | ShellThemeCommand
export type ShortcutSource = 'native-menu' | 'keyboard'
export type AccountStatus = 'unsupported' | 'unavailable' | 'signIn' | 'available' | 'verified'

export interface AppearanceOption {
  readonly value: ThemePreference
  readonly label: string
  readonly action: ShellThemeCommand
}

export const SHELL_APPEARANCE_OPTIONS: readonly AppearanceOption[] = [
  { value: 'system', label: 'Use system setting', action: 'theme-system' },
  { value: 'light', label: 'Light', action: 'theme-light' },
  { value: 'dark', label: 'Dark', action: 'theme-dark' }
] as const

export interface ShellCommandAvailability {
  /** Disables all menu and header actions (for example during blocking modal work). */
  allDisabled?: boolean
  newProfileDisabled?: boolean
  importPackDisabled?: boolean
  focusSearchDisabled?: boolean
  showActivityDisabled?: boolean
  themeDisabled?: boolean
  closeDisabled?: boolean
  accountDisabled?: boolean
  accountBusy?: boolean
}

export interface ShellCommandCallbacks {
  onNewProfile?: (opener: HTMLElement | null) => void
  onImportPack?: (opener: HTMLElement | null) => void
  onFocusSearch?: () => void
  onShowActivity?: () => void
  onThemeChange?: (preference: ThemePreference) => void
  onAccountOpen?: (opener: HTMLElement | null) => void
  onCloseWindow?: () => void
  /** Optional unified observer invoked alongside the specific command callback. */
  onCommand?: (action: ShellMenuAction) => void
}

export interface WindowControlCallbacks {
  onMinimize?: () => void
  onToggleMaximize?: () => void
  onClose?: () => void
  onStartDrag?: (event: PointerEvent) => void
  onDragDoubleClick?: (event: MouseEvent) => void
  onSystemMenu?: (event: MouseEvent) => void
}

export interface ShellWindowState {
  focused?: boolean
  maximized?: boolean
  canMinimize?: boolean
  canMaximize?: boolean
  canClose?: boolean
  minimizeDisabled?: boolean
  maximizeDisabled?: boolean
  closeDisabled?: boolean
  /** Reserved leading inset (px) for native macOS traffic lights in custom chrome mode. */
  trafficLightInsetPx?: number
}

export interface TitlebarMenuProps extends ShellCommandCallbacks {
  variant?: MenuVariant
  platform?: ShellPlatform
  theme?: ThemePreference
  resolvedTheme?: ResolvedTheme
  availability?: ShellCommandAvailability
  disabled?: boolean
  menuLabel?: string
  open?: boolean
  activeMenu?: string
  onOpenChange?: (open: boolean) => void
  onActiveMenuChange?: (value: string) => void
}

export interface WindowControlsProps {
  platform?: ShellPlatform
  chromeMode?: ChromeMode
  focused?: boolean
  maximized?: boolean
  canMinimize?: boolean
  canMaximize?: boolean
  canClose?: boolean
  disabled?: boolean
  minimizeDisabled?: boolean
  maximizeDisabled?: boolean
  closeDisabled?: boolean
  onMinimize?: () => void
  onToggleMaximize?: () => void
  onClose?: () => void
}

export interface TitlebarProps extends ShellCommandCallbacks, WindowControlCallbacks {
  title?: string
  brandMarkSrc?: string
  platform?: ShellPlatform
  chromeMode?: ChromeMode
  menuVariant?: MenuVariant
  menuLabel?: string
  theme?: ThemePreference
  resolvedTheme?: ResolvedTheme
  newActionLabel?: string
  accountStatus?: AccountStatus | null
  accountLabel?: string
  availability?: ShellCommandAvailability
  windowState?: ShellWindowState
  menuOpen?: boolean
  activeMenu?: string
  onMenuOpenChange?: (open: boolean) => void
  onActiveMenuChange?: (value: string) => void
  leading?: Snippet
  actions?: Snippet
}

export interface ShellFrameProps extends TitlebarProps {
  children: Snippet
}

const INTERACTIVE_SELECTOR =
  'button, a, input, select, textarea, summary, [role="button"], [role="menuitem"], [role="menuitemradio"], [role="menuitemcheckbox"], [data-no-drag]'

export function isThemePreference(value: string): value is ThemePreference {
  return value === 'system' || value === 'light' || value === 'dark'
}

export function resolveAccountLabel(status: AccountStatus | null | undefined): string {
  if (status === 'signIn') return 'Sign in with Microsoft'
  if (status === 'available' || status === 'verified') return 'Minecraft account'
  return 'Microsoft account'
}

export function formatShortcut(
  command: ShellMenuCommand,
  platform: ShellPlatform = 'windows'
): string {
  const mac = platform === 'macos'
  switch (command) {
    case 'new-profile':
      return mac ? '⌘N' : 'Ctrl+N'
    case 'import-pack':
      return mac ? '⌘O' : 'Ctrl+O'
    case 'focus-search':
      return mac ? '⌘F' : 'Ctrl+F'
    case 'show-activity':
      return 'F6'
    case 'close-window':
      return mac ? '⌘W' : 'Ctrl+W'
  }
}

export function isInteractiveTarget(target: EventTarget | null): boolean {
  if (!target || typeof Element === 'undefined' || !(target instanceof Element)) return false
  return target.closest(INTERACTIVE_SELECTOR) !== null
}

export function shouldStartWindowDrag(event: PointerEvent): boolean {
  if (event.defaultPrevented || event.button !== 0 || !event.isPrimary) return false
  return !isInteractiveTarget(event.target)
}

export function resolveShortcutAction(event: KeyboardEvent): ShellMenuCommand | null {
  if (event.isComposing || event.altKey || event.shiftKey || event.repeat) return null
  if (event.ctrlKey || event.metaKey) {
    switch (event.key.toLowerCase()) {
      case 'n':
        return 'new-profile'
      case 'o':
        return 'import-pack'
      case 'f':
        return 'focus-search'
      case 'w':
        return 'close-window'
      default:
        return null
    }
  }
  return event.key === 'F6' ? 'show-activity' : null
}

export interface ShortcutGuard {
  accept(action: ShellMenuAction, source: ShortcutSource, now?: number): boolean
  reset(): void
}

/**
 * Prevents duplicate command execution when a native accelerator and a webview
 * keydown listener observe the same shortcut within a short window.
 */
export function createShortcutGuard(windowMs = 200): ShortcutGuard {
  const recent = new Map<ShellMenuAction, { source: ShortcutSource; time: number }>()
  return {
    accept(action: ShellMenuAction, source: ShortcutSource, now = performance.now()): boolean {
      const previous = recent.get(action)
      if (previous && previous.source !== source && now - previous.time < windowMs) {
        return false
      }
      recent.set(action, { source, time: now })
      return true
    },
    reset(): void {
      recent.clear()
    }
  }
}
