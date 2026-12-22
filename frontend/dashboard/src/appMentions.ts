export type OrgAppEntry = {
  slug: string;
  name: string;
  status?: string;
  isBuiltin?: boolean;
};

export type ConnectedAppSummary = {
  slug: string;
  name: string;
  base_url?: string;
  description?: string;
  capabilities?: string[];
  sample_questions?: string[];
  credentials_configured?: boolean;
  has_health_endpoint?: boolean;
  has_assistant_endpoint?: boolean;
  has_patient_reports_endpoint?: boolean;
  patient_lookup_local_only?: boolean;
};

export type MentionableApp = {
  slug: string;
  name: string;
  connected: boolean;
  hasAssistant: boolean;
  hasHealth: boolean;
  credentialsConfigured: boolean;
  isPlatform: boolean;
  description: string;
  baseUrl?: string;
  sampleQuestions?: string[];
};

export type ActiveMentionTrigger = {
  start: number;
  end: number;
  query: string;
};

export type ParsedMentions = {
  mentions: MentionableApp[];
  strippedQuery: string;
};

export const PLATFORM_APP: MentionableApp = {
  slug: "apiman",
  name: "APIMAN Gateway",
  connected: false,
  hasAssistant: true,
  hasHealth: true,
  credentialsConfigured: true,
  isPlatform: true,
  description: "Gateway calls, WATI delivery, AI usage, errors & webhooks",
};

function normalizeSlug(raw: string): string {
  return raw.trim().toLowerCase().replace(/[\s_]+/g, "-");
}

function compactKey(raw: string): string {
  return normalizeSlug(raw).replace(/-/g, "");
}

export function buildMentionableApps(
  orgApps: OrgAppEntry[] = [],
  connectedApps: ConnectedAppSummary[] = [],
): MentionableApp[] {
  const map = new Map<string, MentionableApp>();

  for (const conn of connectedApps) {
    const slug = normalizeSlug(conn.slug);
    if (!slug || slug === "apiman") continue;
    map.set(slug, {
      slug,
      name: conn.name?.trim() || slug,
      connected: true,
      hasAssistant: !!conn.has_assistant_endpoint,
      hasHealth: !!conn.has_health_endpoint,
      credentialsConfigured: conn.credentials_configured !== false,
      isPlatform: false,
      description:
        conn.description?.trim() ||
        "Connected application AI assistant (read-only)",
      baseUrl: conn.base_url,
      sampleQuestions: conn.sample_questions,
    });
  }

  for (const app of orgApps) {
    if (app.status && app.status !== "active") continue;
    const slug = normalizeSlug(app.slug);
    if (!slug) continue;
    if (slug === "apiman" || app.isBuiltin) continue;
    const existing = map.get(slug);
    if (existing) {
      if (app.name?.trim()) existing.name = app.name.trim();
    } else {
      map.set(slug, {
        slug,
        name: app.name?.trim() || slug,
        connected: false,
        hasAssistant: false,
        hasHealth: false,
        credentialsConfigured: false,
        isPlatform: false,
        description: "Gateway traffic tracked · No connected app AI yet",
      });
    }
  }

  const apps = Array.from(map.values()).sort((a, b) => {
    const rank = (x: MentionableApp) =>
      x.connected && x.hasAssistant && x.credentialsConfigured
        ? 0
        : x.connected
          ? 1
          : 2;
    const diff = rank(a) - rank(b);
    return diff !== 0 ? diff : a.slug.localeCompare(b.slug);
  });

  apps.push({ ...PLATFORM_APP });
  return apps;
}

export function findActiveMention(
  text: string,
  cursorPos: number,
): ActiveMentionTrigger | null {
  const safePos = Math.max(0, Math.min(cursorPos, text.length));
  const before = text.slice(0, safePos);
  const match = before.match(/(^|[\s(,;:])@([a-zA-Z0-9_-]*)$/);
  if (!match) return null;
  const query = match[2] ?? "";
  const start = safePos - query.length - 1;
  return { start, end: safePos, query };
}

export function filterMentionableApps(
  apps: MentionableApp[],
  query: string,
): MentionableApp[] {
  const needle = query.trim().toLowerCase();
  if (!needle) return apps;
  const compactNeedle = needle.replace(/[\s_-]+/g, "");
  return apps.filter((app) => {
    const slug = app.slug.toLowerCase();
    const name = app.name.toLowerCase();
    return (
      slug.includes(needle) ||
      name.includes(needle) ||
      compactKey(slug).includes(compactNeedle) ||
      compactKey(name).includes(compactNeedle)
    );
  });
}

export function insertMention(
  text: string,
  trigger: ActiveMentionTrigger,
  slug: string,
): { value: string; cursor: number } {
  const before = text.slice(0, trigger.start);
  const after = text.slice(trigger.end);
  const inserted = `@${slug} `;
  const cleanedAfter = after.startsWith(" ") ? after.slice(1) : after;
  return {
    value: `${before}${inserted}${cleanedAfter}`,
    cursor: before.length + inserted.length,
  };
}

export function parseMentions(
  text: string,
  apps: MentionableApp[],
): ParsedMentions {
  const byKey = new Map<string, MentionableApp>();
  for (const app of apps) {
    byKey.set(app.slug.toLowerCase(), app);
    byKey.set(compactKey(app.slug), app);
  }

  const mentions: MentionableApp[] = [];
  const seen = new Set<string>();
  const stripped = text.replace(
    /(^|[\s(,;:])@([a-zA-Z0-9_-]+)/g,
    (full, prefix: string, token: string) => {
      const hit =
        byKey.get(token.toLowerCase()) ?? byKey.get(compactKey(token));
      if (!hit) return full;
      if (!seen.has(hit.slug)) {
        seen.add(hit.slug);
        mentions.push(hit);
      }
      return prefix;
    },
  );

  return {
    mentions,
    strippedQuery: stripped.replace(/\s+/g, " ").trim(),
  };
}

export function removeMentionFromText(text: string, slug: string): string {
  const target = compactKey(slug);
  return text
    .replace(/(^|[\s(,;:])@([a-zA-Z0-9_-]+)/g, (full, prefix: string, token: string) =>
      compactKey(token) === target ? prefix : full,
    )
    .replace(/\s+/g, " ")
    .trimStart();
}

export function isGatewayMetricQuery(raw: string): boolean {
  const lower = raw.toLowerCase();
  return /\b(gemini|groq|openrouter|sarvam|gateway|rate limit|webhook events?|api calls?|latency|http 200|http 429|http 502|\b429\b|\b502\b|wati calls?|wati errors?|wati traffic|wati status|failed calls?|success rate)\b/.test(
    lower,
  );
}

export function buildNoAppInfoLine(app: MentionableApp): string {
  if (app.connected && app.hasAssistant && !app.credentialsConfigured) {
    const envHint =
      app.slug === "op-report"
        ? " (set OPREPORT_AI_USER and OPREPORT_AI_PASS on the APIMAN server)"
        : "";
    return `No live AI info right now — credentials aren't configured for ${app.slug} yet${envHint}. Public health & UHID PDF checks still work.`;
  }
  return `No info right now — ${app.name} doesn't have a connected app AI yet (only APIMAN gateway traffic is tracked).`;
}

export function formatPerAppMentionReply(
  items: Array<{ slug: string; text: string }>,
): string {
  if (!items.length) return "";
  if (items.length === 1) return `@${items[0].slug}: ${items[0].text}`;
  return items.map((item) => `@${item.slug}: ${item.text}`).join("\n\n");
}

export function monogramForApp(app: MentionableApp): string {
  const parts = app.slug.split("-").filter(Boolean);
  if (parts.length >= 2 && parts[0].length === 2) return parts[0].toUpperCase();
  if (parts.length >= 2) return (parts[0][0] + parts[1][0]).toUpperCase();
  return app.slug.slice(0, 2).toUpperCase();
}

export function appStatusMeta(app: MentionableApp): {
  kind: "platform" | "live" | "no_creds" | "gateway_only";
  label: string;
  hint: string;
} {
  if (app.isPlatform) {
    return {
      kind: "platform",
      label: "Platform",
      hint: "Gateway, WATI, AI usage & webhooks",
    };
  }
  if (app.connected && app.hasAssistant && app.credentialsConfigured) {
    return {
      kind: "live",
      label: "Live AI",
      hint:
        app.slug === "ip-report"
          ? "Discharges, labs & AOSTA HIS"
          : app.slug === "op-report"
            ? "OP lab orders, pending & reports"
            : "Connected app assistant",
    };
  }
  if (app.connected && app.hasAssistant) {
    return {
      kind: "no_creds",
      label: "Creds needed",
      hint:
        app.slug === "op-report"
          ? "OP Lab AI ready — add OPREPORT_AI creds"
          : "Connected, waiting on credentials",
    };
  }
  return {
    kind: "gateway_only",
    label: "Gateway only",
    hint: "No connected app info right now",
  };
}

export function formatGatewayAppBreakdown(
  byApplication: Array<{
    applicationSlug: string;
    totalCalls: number;
    successCalls: number;
    failedCalls: number;
  }>,
  apps: MentionableApp[],
): string {
  const counts = new Map<
    string,
    { totalCalls: number; successCalls: number; failedCalls: number }
  >();
  for (const row of byApplication) {
    const key = normalizeSlug(row.applicationSlug);
    const prev = counts.get(key) ?? {
      totalCalls: 0,
      successCalls: 0,
      failedCalls: 0,
    };
    counts.set(key, {
      totalCalls: prev.totalCalls + row.totalCalls,
      successCalls: prev.successCalls + row.successCalls,
      failedCalls: prev.failedCalls + row.failedCalls,
    });
  }

  const nonPlatform = apps.filter((a) => !a.isPlatform);
  const orderedSlugs: string[] = [];
  for (const app of nonPlatform) orderedSlugs.push(app.slug);
  for (const slug of counts.keys()) {
    if (!orderedSlugs.includes(slug)) orderedSlugs.push(slug);
  }
  if (!orderedSlugs.length) return "";

  const parts = orderedSlugs.map((slug) => {
    const c = counts.get(slug);
    if (!c || c.totalCalls === 0) return `@${slug} no calls in this window`;
    return `@${slug} ${c.totalCalls} call${c.totalCalls === 1 ? "" : "s"} (${c.successCalls} ok, ${c.failedCalls} failed)`;
  });
  return `By app: ${parts.join(" · ")}.`;
}
