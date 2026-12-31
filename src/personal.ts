export interface ProfileSettings {
  name: string
  version: string
  memoryMiB: number
  windowWidth: number
  windowHeight: number
}
export interface PersonalProfile extends ProfileSettings {
  id: string
  displayIcon?: string
  serverAddress?: string | null
  importedPack?: {name: string; loader: string | null; pendingFiles: number} | null
}
export type ProfileMode = 'create' | 'edit' | 'clone'

export interface SettingsValidation {
  state: 'valid' | 'invalid' | 'blocked' | 'cannotValidate'
  message: string
  effective: { java: {
    source: string; requiredMajor: number; major: number | null; version: string | null
    architecture: string | null; managedState: string
  } } | null
  issues: {
    field: string; severity: 'error' | 'warning' | 'unavailable'
    reason: string; selected: string; effective: string; remediation: string
  }[]
}

export interface SetupReport {
  validation?: SettingsValidation
  profileId: string
  version: string
  releaseType: string
  javaMajor: number
  clientBytes: number
  assetIndexBytes: number
  libraryCount: number
  metadataSha1: string
  origin: 'network' | 'cache'
  runtime: {
    state: 'compatible' | 'incompatible' | 'missing'
    version: string | null
    source: string | null
  }
  managedJava: {
    status: 'unsupported' | 'available' | 'repairNeeded' | 'ready'
    major: number
    release?: string
    downloadBytes?: number
  }
  clientFile: {status: 'missing' | 'verified' | 'repairNeeded'}
  gameFilesCached: boolean
  gameFilesPrepared: boolean
  sessionSupported: boolean
  blockedReasons: string[]
}

interface GameFilesIdentity {
  profileId: string
  version: string
  platform: string
  metadataSha1: string
  uniqueFiles: number
  totalBytes: number
}

export interface GameFilesPlan extends GameFilesIdentity {
  libraryFiles: number
  assetObjects: number
  assetNames: number
  loggingFiles: number
}

export interface GameFilesReceipt extends GameFilesIdentity {
  fetchedBytes: number
  reusedBytes: number
}

export interface GameFilesProgress {
  profileId: string
  completedFiles: number
  totalFiles: number
  verifiedBytes: number
  totalBytes: number
  phase: string
}
