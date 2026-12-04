import { describe, expect, it } from 'vitest'
import { reembedWarning, serverConsentSentence, serverStateLine } from './embedServer'
import type { EmbedServerSettings, EmbedServerView } from './ipc'

const settings: EmbedServerSettings = { baseUrl: 'http://box.lan:8080/v1', model: 'm', dim: 1024, prefixDoc: '', prefixQuery: '' }

function view(over: Partial<EmbedServerView> = {}): EmbedServerView {
  return {
    settings,
    tokenSaved: false,
    ready: true,
    host: 'box.lan:8080',
    place: 'network',
    secretError: null,
    inUse: true,
    allowedHere: false,
    npSupports: true,
    ...over,
  }
}

describe('the embedding server', () => {
  it('names the host and where it is before any note leaves', () => {
    expect(serverConsentSentence('Birds', 'box.lan:8080', 'network')).toBe(
      'Embedding sends the text of notes from Birds to box.lan:8080 (on your network), which computes their vectors. Allow it for this folder? Until then, it is searched by words only.',
    )
    expect(serverConsentSentence('Birds', null, null)).toContain('none is set up in Jott')
  })

  it('says where the open folder’s vectors come from', () => {
    expect(serverStateLine(view({ allowedHere: true }))).toBe('In use. Notes from this folder are embedded by box.lan:8080.')
    expect(serverStateLine(view())).toContain('searched by words only')
    expect(serverStateLine(view({ inUse: false }))).toContain('embedded on this computer')
    expect(serverStateLine(view({ inUse: false, npSupports: false }))).toContain('0.10.0')
    expect(serverStateLine(view({ ready: false }))).toContain('the width')
  })

  it('warns only when a save would make np embed everything again', () => {
    expect(reembedWarning(settings, { ...settings, dim: 768 }, true)).toContain('embed every note again')
    expect(reembedWarning(settings, { ...settings, prefixQuery: 'query: ' }, true)).not.toBeNull()
    expect(reembedWarning(settings, { ...settings, baseUrl: 'http://other:1/v1' }, true)).toBeNull()
    expect(reembedWarning(settings, { ...settings, dim: 768 }, false)).toBeNull()
  })
})
