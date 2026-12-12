import type { DemoProfile, DemoProfileEntry } from '../data/demoCatalog';

const MP1_PREFIX = 'mp1:';
const DEADLOCK_STEAM_APP_ID = 1422450;
const DEADLOCK_GAMEBANANA_GAME_ID = 20948;

interface Mp1PortableMod {
  source: string;
  ref: {
    submissionId: number;
    fileId: number;
  };
  enabled: boolean;
  priority: number;
  hint?: {
    name?: string;
    author?: string;
  };
}

interface Mp1Doc {
  format: 'mod-profile';
  schemaVersion: '1.1';
  game: {
    steamAppId: number;
    gameBananaGameId: number;
    name: string;
  };
  exportedBy: {
    tool: string;
  };
  profile: {
    name: string;
    description?: string;
  };
  mods: Mp1PortableMod[];
}

function bytesToBase64Url(bytes: Uint8Array): string {
  let binary = '';
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

function base64UrlToBytes(input: string): Uint8Array {
  const normalized = input.replace(/-/g, '+').replace(/_/g, '/');
  const pad = normalized.length % 4 === 0 ? '' : '='.repeat(4 - (normalized.length % 4));
  const binary = atob(normalized + pad);
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    out[i] = binary.charCodeAt(i);
  }
  return out;
}

async function runTransform(
  input: Uint8Array,
  transform: TransformStream<Uint8Array, Uint8Array>,
): Promise<Uint8Array> {
  const writer = transform.writable.getWriter();
  const writePromise = writer.write(input).then(() => writer.close());

  const reader = transform.readable.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    if (value) {
      chunks.push(value);
      total += value.byteLength;
    }
  }
  await writePromise;

  const out = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return out;
}

async function gzipBytes(input: Uint8Array): Promise<Uint8Array> {
  if (typeof CompressionStream === 'undefined') {
    throw new Error('Browser CompressionStream is unavailable');
  }
  return runTransform(
    input,
    new CompressionStream('gzip') as unknown as TransformStream<Uint8Array, Uint8Array>,
  );
}

async function gunzipBytes(input: Uint8Array): Promise<Uint8Array> {
  if (typeof DecompressionStream === 'undefined') {
    throw new Error('Browser DecompressionStream is unavailable');
  }
  return runTransform(
    input,
    new DecompressionStream('gzip') as unknown as TransformStream<Uint8Array, Uint8Array>,
  );
}

export function buildMp1Document(profile: DemoProfile): Mp1Doc {
  return {
    format: 'mod-profile',
    schemaVersion: '1.1',
    game: {
      steamAppId: DEADLOCK_STEAM_APP_ID,
      gameBananaGameId: DEADLOCK_GAMEBANANA_GAME_ID,
      name: 'Deadlock',
    },
    exportedBy: {
      tool: 'shiv',
    },
    profile: {
      name: profile.name,
      ...(profile.description ? { description: profile.description } : {}),
    },
    mods: profile.mods.map((mod, idx) => ({
      source: 'gamebanana',
      ref: {
        submissionId: mod.submissionId,
        fileId: mod.fileId,
      },
      enabled: mod.enabled,
      priority: idx + 1,
      hint: {
        name: mod.name,
        author: mod.author,
      },
    })),
  };
}

/**
 * Encodes a profile into a real Shiv `mp1:<base64url(gzip(json))>` v1.1 share code.
 */
export async function encodeMp1ShareCode(profile: DemoProfile): Promise<string> {
  const json = JSON.stringify(buildMp1Document(profile));
  const compressed = await gzipBytes(new TextEncoder().encode(json));
  return `${MP1_PREFIX}${bytesToBase64Url(compressed)}`;
}

/**
 * Decodes a real Shiv `mp1:` share code into a DemoProfile.
 */
export async function decodeMp1ShareCode(code: string): Promise<DemoProfile> {
  const trimmed = code.trim();
  if (!trimmed.startsWith(MP1_PREFIX)) {
    throw new Error('Share code must start with mp1:');
  }
  const payload = trimmed.slice(MP1_PREFIX.length);
  if (!payload) {
    throw new Error('Share code payload is empty');
  }
  const rawBytes = await gunzipBytes(base64UrlToBytes(payload));
  const parsed = JSON.parse(new TextDecoder().decode(rawBytes)) as Partial<Mp1Doc>;

  if (parsed.format !== 'mod-profile') {
    throw new Error('Unsupported profile format (expected mod-profile)');
  }
  if (!parsed.schemaVersion || !String(parsed.schemaVersion).startsWith('1.')) {
    throw new Error('Unsupported mp1 schema version');
  }
  if (parsed.game?.steamAppId !== DEADLOCK_STEAM_APP_ID) {
    throw new Error('Profile targets a different game (expected Deadlock)');
  }

  const name = parsed.profile?.name?.trim() || 'Imported Profile';
  const description = parsed.profile?.description?.trim() || 'Imported from mp1: share code.';
  const rawMods = Array.isArray(parsed.mods) ? parsed.mods : [];
  const mods: DemoProfileEntry[] = rawMods.map((entry, idx) => {
    const subId = Number(entry?.ref?.submissionId) || 500000 + idx;
    const fileId = Number(entry?.ref?.fileId) || 1000000 + idx;
    return {
      id: `imported-${subId}-${fileId}-${idx}`,
      submissionId: subId,
      fileId,
      name: entry?.hint?.name?.trim() || `Mod #${subId}`,
      author: entry?.hint?.author?.trim() || 'Community',
      category: 'Imported',
      enabled: entry?.enabled !== false,
    };
  });

  return {
    id: `imported-${Date.now()}`,
    name,
    description,
    mods,
  };
}
