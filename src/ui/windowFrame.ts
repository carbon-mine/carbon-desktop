// SPDX-License-Identifier: MPL-2.0
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import {
  isInteractiveTarget,
  type ChromeMode,
  type ShellPlatform,
  type ShellWindowState
} from './shell'

export type WindowFrameAction =
  | 'minimize'
  | 'toggleMaximize'
  | 'close'
  | 'startDrag'
  | 'showSystemMenu'

export interface WindowFrameState {
  platform: ShellPlatform
  chromeMode: ChromeMode
  focused: boolean
  maximized: boolean
  canMinimize: boolean
  canMaximize: boolean
  canClose: boolean
}

export function detectShellPlatform(): ShellPlatform {
  if (typeof document !== 'undefined') {
    const marked = document.documentElement.dataset.desktopPlatform
    if (marked === 'windows' || marked === 'linux' || marked === 'macos') return marked
  }
  if (typeof navigator !== 'undefined') {
    const ua = navigator.userAgent
    if (/Windows/i.test(ua)) return 'windows'
    if (/Macintosh|Mac OS X/i.test(ua)) return 'macos'
    if (/Linux/i.test(ua)) return 'linux'
  }
  return 'unknown'
}

export function nativeFallbackState(
  platform: ShellPlatform = detectShellPlatform()
): WindowFrameState {
  return {
    platform,
    chromeMode: 'native',
    focused: typeof document !== 'undefined' ? document.hasFocus() : true,
    maximized: false,
    canMinimize: true,
    canMaximize: true,
    canClose: true
  }
}

export function toShellWindowState(frame: WindowFrameState): ShellWindowState {
  return {
    focused: frame.focused,
    maximized: frame.maximized,
    canMinimize: frame.canMinimize,
    canMaximize: frame.canMaximize,
    canClose: frame.canClose
  }
}

function isValidPlatform(value: unknown): value is ShellPlatform {
  return value === 'windows' || value === 'linux' || value === 'macos' || value === 'unknown'
}

function isValidChromeMode(value: unknown): value is ChromeMode {
  return value === 'custom' || value === 'native'
}

function isValidFrameState(value: unknown): value is WindowFrameState {
  if (!value || typeof value !== 'object') return false
  const candidate = value as Record<string, unknown>
  return (
    isValidPlatform(candidate.platform) &&
    isValidChromeMode(candidate.chromeMode) &&
    typeof candidate.focused === 'boolean' &&
    typeof candidate.maximized === 'boolean' &&
    typeof candidate.canMinimize === 'boolean' &&
    typeof candidate.canMaximize === 'boolean' &&
    typeof candidate.canClose === 'boolean'
  )
}

export async function restoreNativeWindowChrome(): Promise<WindowFrameState> {
  try {
    const next = await invoke<unknown>('set_window_chrome', { custom: false })
    if (isValidFrameState(next)) return next
  } catch {
    // Fall through to local native fallback state.
  }
  return nativeFallbackState()
}

export async function enableCustomWindowChrome(): Promise<WindowFrameState> {
  const platform = detectShellPlatform()
  if (platform !== 'windows') return nativeFallbackState(platform)
  try {
    const next = await invoke<unknown>('set_window_chrome', { custom: true })
    if (isValidFrameState(next)) return next
  } catch {
    // Restore OS chrome explicitly if enabling custom chrome threw or returned an invalid state.
  }
  return restoreNativeWindowChrome()
}

export async function readWindowFrameState(): Promise<WindowFrameState> {
  try {
    const next = await invoke<unknown>('window_frame_state')
    if (isValidFrameState(next)) return next
  } catch {
    // Keep safe native fallback state.
  }
  return nativeFallbackState()
}

export async function runWindowFrameAction(action: WindowFrameAction): Promise<boolean> {
  try {
    await invoke('window_frame_action', { action })
    return true
  } catch {
    return false
  }
}

export async function listenWindowFrameState(
  onChange: (state: WindowFrameState) => void
): Promise<() => void> {
  try {
    return await listen<unknown>('window-frame-state', ({ payload }) => {
      if (isValidFrameState(payload)) onChange(payload)
    })
  } catch {
    return () => {}
  }
}

/**
 * Intercepts primary mousedown on the custom titlebar drag region in capture phase so Tauri's
 * built-in bubble drag.js script cannot invoke ungranted plugin:window|* commands.
 */
export function installCustomDragInterceptor(
  isCustomActive: () => boolean,
  onAction: (action: 'startDrag' | 'toggleMaximize') => void
): () => void {
  const handleMouseDown = (event: MouseEvent) => {
    if (!isCustomActive() || event.defaultPrevented || event.button !== 0) return
    if (event.detail !== 1 && event.detail !== 2) return
    const target = event.target
    if (!(target instanceof Element)) return
    const bar = target.closest('.carbon-shell-titlebar.custom')
    if (!bar || isInteractiveTarget(target)) return
    event.preventDefault()
    event.stopImmediatePropagation()
    onAction(event.detail === 2 ? 'toggleMaximize' : 'startDrag')
  }
  document.addEventListener('mousedown', handleMouseDown, true)
  return () => document.removeEventListener('mousedown', handleMouseDown, true)
}
