// Images in chats: what tools return (an emulator screenshot, a PNG Claude reads) and what the user pastes or drops.
// Each is kept once by its content's hash in the user data folder (chat-images/<sha1>.<ext>), so a transcript names
// it instead of holding its bytes, and the panel shows it from GET /api/chat/image?name=.

import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { userDataDir } from '../files.ts';

export const IMAGE_TYPES: Record<string, string> = { 'image/png': 'png', 'image/jpeg': 'jpg', 'image/gif': 'gif', 'image/webp': 'webp' };
const NAME = /^[a-f0-9]{40}\.(png|jpg|gif|webp)$/;
/** Images larger than this are not kept (the API takes at most about 5 MB per image anyway). */
const MAX_BYTES = 20 * 1024 * 1024;

export function imagesDir(): string {
  return join(userDataDir(), 'chat-images');
}

export function isImageName(name: string | null): name is string {
  return !!name && NAME.test(name);
}

export function mediaTypeOf(name: string): string {
  const ext = name.split('.').pop();
  return Object.entries(IMAGE_TYPES).find(([, e]) => e === ext)?.[0] ?? 'application/octet-stream';
}

/** Keeps an image (base64) and returns its name; undefined for a type the chat does not show, or too large. */
export function storeImage(mediaType: string, base64: string): string | undefined {
  const ext = IMAGE_TYPES[mediaType.toLowerCase()];
  if (!ext || base64.length > (MAX_BYTES * 4) / 3) { return undefined; }
  const bytes = Buffer.from(base64, 'base64');
  const name = `${createHash('sha1').update(bytes).digest('hex')}.${ext}`;
  const path = join(imagesDir(), name);
  if (!existsSync(path)) {
    mkdirSync(imagesDir(), { recursive: true });
    writeFileSync(path, bytes);
  }
  return name;
}
