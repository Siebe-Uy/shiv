export function normalizeBase(base: string = import.meta.env.BASE_URL): string {
  const trimmed = base.replace(/\/+$/, '');
  return trimmed === '' ? '' : trimmed.startsWith('/') ? trimmed : `/${trimmed}`;
}

export function withBase(path: string, base?: string): string {
  const prefix = normalizeBase(base);
  const clean = path.startsWith('/') ? path : `/${path}`;
  if (clean === '/') {
    return prefix ? `${prefix}/` : '/';
  }
  return `${prefix}${clean}`;
}
