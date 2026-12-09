import rawMeta from '../generated/site-meta.json';
import { withBase } from './paths';

export interface DocMetaEntry {
  title: string;
  description: string;
  section: string;
  order: number;
  slug: string;
  href: string;
}

export interface DocsSectionGroup {
  section: string;
  items: DocMetaEntry[];
}

export interface SiteMeta {
  version: string;
  repo: string;
  releaseUrl: string;
  repoUrl: string;
  docs: DocMetaEntry[];
}

export function getSiteMeta(): SiteMeta {
  const docs: DocMetaEntry[] = rawMeta.docs.map((item) => ({
    title: item.title,
    description: item.description,
    section: item.section,
    order: item.order,
    slug: item.slug,
    href: withBase(`/docs/${item.slug}/`),
  }));

  return {
    version: rawMeta.version,
    repo: rawMeta.repo,
    releaseUrl: rawMeta.releaseUrl,
    repoUrl: rawMeta.repoUrl,
    docs,
  };
}

export function groupDocsBySection(docs: DocMetaEntry[]): DocsSectionGroup[] {
  const map = new Map<string, DocMetaEntry[]>();
  for (const item of docs) {
    const bucket = map.get(item.section);
    if (bucket) {
      bucket.push(item);
    } else {
      map.set(item.section, [item]);
    }
  }
  return Array.from(map.entries()).map(([section, items]) => ({
    section,
    items,
  }));
}
