/**
 * Vault-local image utilities: relative path arithmetic from a note to `assets/`, clipboard/drop file reading,
 * and cached `blob:` URL loading backed by `readVaultImage` (`PathGuard` + raster signature verified in Rust).
 */

import { readVaultImage } from './ipc'

export const JOTT_TREE_DRAG_MIME = 'application/x-jott-rel'

const RASTER_EXT = /\.(png|jpe?g|gif|webp)$/i

export function isRasterImageName(pathOrName: string): boolean {
  return RASTER_EXT.test(pathOrName.trim())
}

/** Relative Markdown path from `fromNoteRel` (e.g. `daily/2026-12-17.md`) to `targetRel` (e.g. `assets/pic.png`). */
export function relativeVaultLink(fromNoteRel: string | null, targetRel: string): string {
  const cleanTarget = targetRel.replace(/\\/g, '/').replace(/^\/+/, '')
  if (!fromNoteRel) return encodeSpaces(cleanTarget)
  const cleanFrom = fromNoteRel.replace(/\\/g, '/').replace(/^\/+/, '')
  const fromDir = cleanFrom.includes('/') ? cleanFrom.slice(0, cleanFrom.lastIndexOf('/')).split('/').filter(Boolean) : []
  const toParts = cleanTarget.split('/').filter(Boolean)
  if (toParts.length === 0) return encodeSpaces(cleanTarget)
  const toDir = toParts.slice(0, -1)
  const fileName = toParts[toParts.length - 1]

  let common = 0
  while (common < fromDir.length && common < toDir.length && fromDir[common] === toDir[common]) {
    common++
  }

  const out: string[] = []
  for (let i = common; i < fromDir.length; i++) out.push('..')
  for (let i = common; i < toDir.length; i++) out.push(toDir[i])
  out.push(fileName)
  return encodeSpaces(out.join('/'))
}

function encodeSpaces(path: string): string {
  return path.replace(/ /g, '%20')
}

export function formatImageMarkdown(alt: string, relLink: string): string {
  const cleanAlt = alt.replace(/[[\]\r\n]/g, ' ').trim() || 'image'
  return `![${cleanAlt}](${relLink})`
}

export async function fileToBase64(file: Blob): Promise<string> {
  const buffer = await file.arrayBuffer()
  const bytes = new Uint8Array(buffer)
  let binary = ''
  const chunk = 0x8000
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk))
  }
  return btoa(binary)
}

function base64ToBytes(base64: string): Uint8Array {
  const binary = atob(base64)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i)
  }
  return bytes
}

const urlCache = new Map<string, string>()
const pendingLoads = new Map<string, Promise<string | null>>()

/** Load a verified vault raster image as a cached `blob:` URL; returns `null` if missing or not a raster image. */
export async function loadVaultImageUrl(rel: string): Promise<string | null> {
  const key = rel.replace(/\\/g, '/').replace(/^\/+/, '')
  if (!key || !isRasterImageName(key)) return null
  const cached = urlCache.get(key)
  if (cached) return cached
  const inflight = pendingLoads.get(key)
  if (inflight) return inflight

  const task = (async () => {
    try {
      const dto = await readVaultImage(key)
      const bytes = base64ToBytes(dto.base64)
      const blob = new Blob([bytes], { type: dto.mime })
      const url = typeof URL.createObjectURL === 'function' ? URL.createObjectURL(blob) : `blob:jott/${key}`
      urlCache.set(key, url)
      return url
    } catch {
      return null
    } finally {
      pendingLoads.delete(key)
    }
  })()

  pendingLoads.set(key, task)
  return task
}

export function invalidateVaultImage(rel: string): void {
  const key = rel.replace(/\\/g, '/').replace(/^\/+/, '')
  const url = urlCache.get(key)
  if (url && typeof URL.revokeObjectURL === 'function' && url.startsWith('blob:') && !url.startsWith('blob:jott/')) {
    try {
      URL.revokeObjectURL(url)
    } catch {
      // Ignore revoke errors in test environments.
    }
  }
  urlCache.delete(key)
}

export function clearVaultImageCache(): void {
  for (const key of [...urlCache.keys()]) {
    invalidateVaultImage(key)
  }
  pendingLoads.clear()
}

/** Extract raster `File` objects from a drag-and-drop `DataTransfer` or clipboard `DataTransfer`. */
export function extractImageFiles(transfer: DataTransfer | null): File[] {
  if (!transfer) return []
  const out: File[] = []
  if (transfer.items && transfer.items.length > 0) {
    for (let i = 0; i < transfer.items.length; i++) {
      const item = transfer.items[i]
      if (item.kind === 'file') {
        const file = item.getAsFile()
        if (file && (file.type.startsWith('image/') || isRasterImageName(file.name))) {
          if (file.type !== 'image/svg+xml') out.push(file)
        }
      }
    }
  }
  if (out.length === 0 && transfer.files && transfer.files.length > 0) {
    for (let i = 0; i < transfer.files.length; i++) {
      const file = transfer.files[i]
      if ((file.type.startsWith('image/') && file.type !== 'image/svg+xml') || isRasterImageName(file.name)) {
        out.push(file)
      }
    }
  }
  return out
}
