// SPDX-License-Identifier: MPL-2.0
import { invoke } from '@tauri-apps/api/core'
import type { LibraryWorldItem } from './types'

export type Scope = 'instances' | 'worlds'
export type Member = { kind: 'instance'; id: string } |
  { kind: 'world'; instance: string; directory: string }
export interface Folder {
  id: string
  label: string
  scope: Scope
  members: { member: Member; resolution: 'resolved' | 'unknown' | 'missing' }[]
}
export interface FolderSnapshot {
  revision: string | null
  folders: Folder[]
}
export type FolderAction =
  | { kind: 'create'; scope: Scope; label: string }
  | { kind: 'rename'; id: string; label: string }
  | { kind: 'reorder'; id: string; index: number }
  | { kind: 'remove'; id: string }
  | { kind: 'file' | 'unfile' | 'pruneMissing'; id: string; members: Member[] }

export function worldMember(world: LibraryWorldItem): Member | null {
  return world.directory
    ? { kind: 'world', instance: world.profileId, directory: world.directory }
    : null
}

export function memberKey(member: Member) {
  return member.kind === 'instance' ? member.id : JSON.stringify([member.instance, member.directory])
}

export function readFolders() {
  return invoke<FolderSnapshot>('read_library_folders')
}

// Never replay a rejected write against a newer revision.
export function updateFolders(observed: FolderSnapshot, action: FolderAction) {
  return invoke<FolderSnapshot>('change_library_folders', { revision: observed.revision, action })
}
