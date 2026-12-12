import type { DemoProfile, DemoProfileEntry } from '../data/demoCatalog';

const MP1_PREFIX = 'mp1:';
const DEADLOCK_STEAM_APP_ID = 1422450;
const DEADLOCK_GAMEBANANA_GAME_ID = 20948;

export const MAX_MP1_COMPRESSED_BYTES = 512 * 1024;
export const MAX_MP1_JSON_BYTES = 2 * 1024 * 1024;

let nextImportedId = 1;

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
    category?: string;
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
  if (input.length > MAX_MP1_COMPRESSED_BYTES * 2) {
    throw new Error('Share code exceeds maximum allowed size');
  }
  const normalized = input.replace(/-/g, '+').replace(/_/g, '/');
  const pad = normalized.length % 4 === 0 ? '' : '='.repeat(4 - (normalized.length % 4));
  let binary: string;
  try {
    binary = atob(normalized + pad);
  } catch {
    throw new Error('Invalid base64 payload in share code');
  }
  if (binary.length > MAX_MP1_COMPRESSED_BYTES) {
    throw new Error('Share code payload exceeds 512 KiB limit');
  }
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    out[i] = binary.charCodeAt(i);
  }
  return out;
}

async function runTransform(
  input: Uint8Array,
  transform: TransformStream<Uint8Array, Uint8Array>,
  maxOutputBytes: number,
): Promise<Uint8Array> {
  const writer = transform.writable.getWriter();
  const writePromise = writer.write(input).then(
    () => writer.close(),
    () => undefined,
  );

  const reader = transform.readable.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (value) {
        total += value.byteLength;
        if (total > maxOutputBytes) {
          await reader.cancel();
          throw new Error('Decompressed share code exceeds 2 MiB limit');
        }
        chunks.push(value);
      }
    }
  } finally {
    await writePromise;
  }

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
    MAX_MP1_COMPRESSED_BYTES,
  );
}

async function decompressPayload(raw: Uint8Array): Promise<Uint8Array> {
  // Accept uncompressed JSON directly if it starts with '{' or '['.
  let firstNonWs = 0;
  while (firstNonWs < raw.length && raw[firstNonWs] <= 32) {
    firstNonWs++;
  }
  if (raw[firstNonWs] === 0x7b || raw[firstNonWs] === 0x5b) {
    return raw;
  }

  if (typeof DecompressionStream === 'undefined') {
    throw new Error('Browser DecompressionStream is unavailable');
  }

  const formats: CompressionFormat[] = ['gzip', 'deflate', 'deflate-raw'];
  let lastErr: unknown;
  for (const fmt of formats) {
    try {
      return await runTransform(
        raw,
        new DecompressionStream(fmt) as unknown as TransformStream<Uint8Array, Uint8Array>,
        MAX_MP1_JSON_BYTES,
      );
    } catch (err) {
      if (err instanceof Error && err.message.includes('2 MiB limit')) {
        throw err;
      }
      lastErr = err;
    }
  }
  throw new Error(
    lastErr instanceof Error ? lastErr.message : 'Could not decompress share code payload',
  );
}

function parsePositiveInt(val: unknown): number | null {
  if (typeof val === 'number' && Number.isInteger(val) && val > 0) {
    return val;
  }
  if (typeof val === 'string' && /^\d+$/.test(val.trim())) {
    const n = Number(val.trim());
    return Number.isSafeInteger(n) && n > 0 ? n : null;
  }
  return null;
}

function parseV1Doc(parsed: Record<string, unknown>): DemoProfile {
  if (parsed.format !== 'mod-profile') {
    throw new Error('Unsupported profile format (expected mod-profile)');
  }
  if (!parsed.schemaVersion || !String(parsed.schemaVersion).startsWith('1.')) {
    throw new Error('Unsupported mp1 schema version');
  }
  const game = parsed.game as Record<string, unknown> | undefined;
  if (game?.steamAppId !== DEADLOCK_STEAM_APP_ID) {
    throw new Error('Profile targets a different game (expected Deadlock)');
  }

  const profileMeta = parsed.profile as Record<string, unknown> | undefined;
  const name =
    typeof profileMeta?.name === 'string' && profileMeta.name.trim()
      ? profileMeta.name.trim()
      : 'Imported Profile';
  const description =
    typeof profileMeta?.description === 'string' && profileMeta.description.trim()
      ? profileMeta.description.trim()
      : 'Imported from mp1: share code.';

  if (!Array.isArray(parsed.mods)) {
    throw new Error('Invalid mod profile JSON: missing mods array');
  }

  const indexed: { priority: number; idx: number; entry: DemoProfileEntry }[] = [];
  for (let idx = 0; idx < parsed.mods.length; idx++) {
    const raw = parsed.mods[idx] as Record<string, unknown> | null;
    if (!raw || typeof raw !== 'object') {
      throw new Error(`Invalid mod entry at index ${idx}`);
    }
    const ref = raw.ref as Record<string, unknown> | undefined;
    const subId = parsePositiveInt(ref?.submissionId);
    const fileId = parsePositiveInt(ref?.fileId);
    if (subId === null || fileId === null) {
      throw new Error(`Invalid mod reference at index ${idx}: missing submissionId/fileId`);
    }
    const hint = raw.hint as Record<string, unknown> | undefined;
    const source =
      typeof raw.source === 'string' && raw.source.trim() ? raw.source.trim() : 'gamebanana';
    const modName =
      typeof hint?.name === 'string' && hint.name.trim() ? hint.name.trim() : `Mod #${subId}`;
    const author =
      typeof hint?.author === 'string' && hint.author.trim() ? hint.author.trim() : 'Community';
    const category =
      typeof hint?.category === 'string' && hint.category.trim()
        ? hint.category.trim()
        : 'Imported';
    const priority = typeof raw.priority === 'number' ? raw.priority : idx + 1;

    indexed.push({
      priority,
      idx,
      entry: {
        id: `imported-${nextImportedId++}-${subId}-${fileId}`,
        source,
        submissionId: subId,
        fileId,
        name: modName,
        author,
        category,
        enabled: raw.enabled !== false,
      },
    });
  }

  indexed.sort((a, b) => a.priority - b.priority || a.idx - b.idx);

  return {
    id: `imported-${nextImportedId++}`,
    name,
    description,
    mods: indexed.map((item) => item.entry),
  };
}

function parseLegacyDoc(parsed: unknown): DemoProfile {
  let name = 'Imported Profile';
  let list: unknown[];

  if (Array.isArray(parsed)) {
    list = parsed;
  } else if (parsed && typeof parsed === 'object') {
    const obj = parsed as Record<string, unknown>;
    const rawName = obj.name ?? obj.n;
    if (typeof rawName === 'string' && rawName.trim()) {
      name = rawName.trim();
    }
    const rawMods = obj.mods ?? obj.m ?? obj.entries;
    if (!Array.isArray(rawMods)) {
      throw new Error('Invalid mod profile JSON: missing mods array');
    }
    list = rawMods;
  } else {
    throw new Error('Invalid mod profile JSON: expected object or array');
  }

  const mods: DemoProfileEntry[] = [];
  for (let idx = 0; idx < list.length; idx++) {
    const item = list[idx];
    const directId = parsePositiveInt(item);
    if (directId !== null) {
      mods.push({
        id: `imported-${nextImportedId++}-${directId}`,
        source: 'gamebanana',
        submissionId: directId,
        fileId: directId,
        name: `Mod #${directId}`,
        author: 'Community',
        category: 'Imported',
        enabled: true,
      });
      continue;
    }

    if (Array.isArray(item)) {
      const tupleId = parsePositiveInt(item[0]);
      if (tupleId === null) {
        throw new Error(`Invalid legacy mod tuple at index ${idx}`);
      }
      const isAudio =
        typeof item[1] === 'string' && /^(sound|audio)$/i.test(item[1].trim());
      mods.push({
        id: `imported-${nextImportedId++}-${tupleId}`,
        source: 'gamebanana',
        submissionId: tupleId,
        fileId: tupleId,
        name: `Mod #${tupleId}`,
        author: 'Community',
        category: isAudio ? 'Audio' : 'Imported',
        enabled: typeof item[2] === 'boolean' ? item[2] : true,
      });
      continue;
    }

    if (item && typeof item === 'object') {
      const obj = item as Record<string, unknown>;
      const id = parsePositiveInt(obj.remoteId ?? obj.remote_id ?? obj.gbId ?? obj.id ?? obj.m);
      if (id === null) {
        throw new Error(`Invalid mod entry at index ${idx}: missing mod ID`);
      }
      const fileId = parsePositiveInt(obj.fileId ?? obj.file_id) ?? id;
      const rawModName = obj.name ?? obj.n;
      const modName =
        typeof rawModName === 'string' && rawModName.trim()
          ? rawModName.trim()
          : `Mod #${id}`;
      const isAudio = obj.isAudio === true || obj.is_audio === true;
      mods.push({
        id: `imported-${nextImportedId++}-${id}-${fileId}`,
        source: 'gamebanana',
        submissionId: id,
        fileId,
        name: modName,
        author: 'Community',
        category: isAudio ? 'Audio' : 'Imported',
        enabled: obj.enabled !== false,
      });
      continue;
    }

    throw new Error(`Invalid mod entry at index ${idx}`);
  }

  return {
    id: `imported-${nextImportedId++}`,
    name,
    description: 'Imported from legacy mp1: share code.',
    mods,
  };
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
      source: mod.source || 'gamebanana',
      ref: {
        submissionId: mod.submissionId,
        fileId: mod.fileId,
      },
      enabled: mod.enabled,
      priority: idx + 1,
      hint: {
        name: mod.name,
        author: mod.author,
        category: mod.category,
      },
    })),
  };
}

/**
 * Encodes a profile into a spec-conformant `mp1:<base64url(gzip(json))>` v1.1 share code.
 */
export async function encodeMp1ShareCode(profile: DemoProfile): Promise<string> {
  const json = JSON.stringify(buildMp1Document(profile));
  const compressed = await gzipBytes(new TextEncoder().encode(json));
  return `${MP1_PREFIX}${bytesToBase64Url(compressed)}`;
}

/**
 * Decodes either `mp1` v1.1 (`mod-profile`) or legacy flat `mp1:` share codes
 * (case-insensitive prefix, gzip / zlib / raw deflate / uncompressed JSON) with
 * bounded compressed/decompressed byte caps.
 */
export async function decodeMp1ShareCode(code: string): Promise<DemoProfile> {
  const trimmed = code.trim();
  if (!trimmed.toLowerCase().startsWith(MP1_PREFIX)) {
    throw new Error('Share code must start with mp1:');
  }
  const payload = trimmed.slice(MP1_PREFIX.length);
  if (!payload) {
    throw new Error('Share code payload is empty');
  }
  const rawBytes = await decompressPayload(base64UrlToBytes(payload));
  let parsed: unknown;
  try {
    parsed = JSON.parse(new TextDecoder().decode(rawBytes));
  } catch {
    throw new Error('Invalid mod profile JSON');
  }

  if (parsed && typeof parsed === 'object' && !Array.isArray(parsed) && 'format' in parsed) {
    return parseV1Doc(parsed as Record<string, unknown>);
  }
  return parseLegacyDoc(parsed);
}
