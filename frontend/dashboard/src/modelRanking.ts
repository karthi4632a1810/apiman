import type { AnalyticsSummary, ApiUsage } from "./watiAnalytics";

export function asksForTopModel(question: string) {
  return (
    /\bmodels?\b/i.test(question) &&
    /\b(most|more|highest|top|busiest|leading|maximum|max|largest|frequent(?:ly)?)\b/i.test(
      question,
    ) &&
    !/\b(?:which|what)\s+(?:app(?:lication)?|service)\b/i.test(question)
  );
}

export function endpointKey(row: ApiUsage) {
  return JSON.stringify([row.providerSlug, row.method, row.routePath]);
}

export function rankModels(
  summary: AnalyticsSummary,
  outcome: "all" | "success" | "failed",
) {
  const metric =
    outcome === "failed"
      ? "failedCalls"
      : outcome === "success"
        ? "successCalls"
        : "totalCalls";
  const groups = new Map<
    string,
    {
      name: string;
      rows: ApiUsage[];
      totalCalls: number;
      successCalls: number;
      failedCalls: number;
    }
  >();
  let identified = 0;
  for (const row of summary.byEndpoint) {
    const name = row.routePath.match(/\/models\/([^/:?#]+)/i)?.[1];
    if (!name) continue;
    const key = JSON.stringify([row.providerSlug, name]);
    const group = groups.get(key) ?? {
      name,
      rows: [] as ApiUsage[],
      totalCalls: 0,
      successCalls: 0,
      failedCalls: 0,
    };
    group.rows.push(row);
    group.totalCalls += row.totalCalls;
    group.successCalls += row.successCalls;
    group.failedCalls += row.failedCalls;
    identified += row.totalCalls;
    groups.set(key, group);
  }
  const sorted = [...groups.values()]
    .filter((group) => group[metric] > 0)
    .sort((a, b) => b[metric] - a[metric]);
  const winners = sorted.filter((group) => group[metric] === sorted[0][metric]);
  const top = winners[0];
  const kind =
    outcome === "all"
      ? "calls"
      : outcome === "failed"
        ? "failed calls"
        : "successful calls";
  if (!top)
    return {
      answer:
        summary.totals[metric] === 0
          ? "I found no " + kind + " for these filters."
          : "The API paths don’t identify which model handled these calls, so I can’t rank them.",
      keys: [] as string[],
    };
  const lines = winners.map((group) => {
    group.rows.sort((a, b) => b[metric] - a[metric]);
    const route = group.rows
      .map((row) => row.method + " " + row.routePath)
      .join("\n");
    return (
      group.name +
      (winners.length === 1 ? " had the most " + kind + ". " : " · ") +
      group.totalCalls.toLocaleString() +
      (group.totalCalls === 1 ? " call" : " calls") +
      " in total, " +
      group.successCalls.toLocaleString() +
      " succeeded and " +
      group.failedCalls.toLocaleString() +
      " failed.\n" +
      route
    );
  });
  const unknown = summary.totals.totalCalls - identified;
  return {
    answer:
      (winners.length > 1 ? "There’s a tie for the most " + kind + ".\n" : "") +
      lines.join("\n\n") +
      (unknown > 0
        ? "\nI excluded " +
          unknown.toLocaleString() +
          (unknown === 1
            ? " call whose API path didn’t identify a model."
            : " calls whose API paths didn’t identify a model.")
        : ""),
    keys: winners.flatMap((group) => group.rows.map(endpointKey)),
  };
}
