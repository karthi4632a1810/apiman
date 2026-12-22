import { useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type PointerEvent } from "react";
import { ChartSpline, Table2 } from "lucide-react";
import { label, successRate } from "./analyticsTime";
import { SERVICE_LINE_META, SERVICE_SERIES_ORDER, type ServiceSeriesKey, type ServiceLineSpec } from "./providers";
import { SharedElement } from "./viewTransition";
import type { CallBucket, Interval, ServiceSeriesPoint } from "./watiAnalytics";

type PlottedLine = {
  spec: ServiceLineSpec;
  counts: number[];
  total: number;
};

function buildPlottedLines(
  series: CallBucket[],
  serviceSeries?: ServiceSeriesPoint[],
  seriesKeys?: ServiceSeriesKey[],
): PlottedLine[] {
  if (!serviceSeries || serviceSeries.length === 0) {
    if (!seriesKeys || seriesKeys.length === 0) return [];
  }
  const byKey = new Map<string, Map<string, number>>();
  for (const pt of serviceSeries ?? []) {
    let inner = byKey.get(pt.seriesKey);
    if (!inner) {
      inner = new Map<string, number>();
      byKey.set(pt.seriesKey, inner);
    }
    inner.set(pt.bucket, (inner.get(pt.bucket) ?? 0) + pt.totalCalls);
  }
  const candidateKeys: ServiceSeriesKey[] = seriesKeys
    ? seriesKeys
    : SERVICE_SERIES_ORDER.filter((key) => {
        const inner = byKey.get(key);
        if (!inner) return false;
        for (const v of inner.values()) if (v > 0) return true;
        return false;
      });
  return candidateKeys.map((key) => {
    const spec = SERVICE_LINE_META[key];
    const inner = byKey.get(key);
    const counts = series.map((b) => inner?.get(b.bucket) ?? 0);
    const total = counts.reduce((acc, n) => acc + n, 0);
    return { spec, counts, total };
  });
}

type Point = { x: number; y: number };

// Horizontal control points keep interpolation inside the range of adjacent values.
function curve(points: Point[]) {
  return points
    .map(({ x, y }, i) => {
      if (i === 0) return `M${x},${y}`;
      const previous = points[i - 1];
      const dx = (x - previous.x) * 0.38;
      return `C${previous.x + dx},${previous.y} ${x - dx},${y} ${x},${y}`;
    })
    .join(" ");
}

function LineGradient({ id }: { id: string }) {
  return (
    <linearGradient id={id} gradientUnits="userSpaceOnUse" x1="0" x2="100%" y1="0" y2="0">
      <stop stopColor="var(--line-start)" />
      <stop offset="1" stopColor="var(--line-end)" />
    </linearGradient>
  );
}

export function Sparkline({
  interval = "day",
  series,
  serviceSeries,
  seriesKeys,
}: {
  interval?: Interval;
  series: CallBucket[];
  serviceSeries?: ServiceSeriesPoint[];
  seriesKeys?: ServiceSeriesKey[];
}) {
  const id = useId();
  const [hover, setHover] = useState<number>();
  const lines = useMemo(
    () => buildPlottedLines(series, serviceSeries, seriesKeys),
    [series, serviceSeries, seriesKeys],
  );
  const filteredMode = seriesKeys !== undefined;
  const multi = filteredMode || lines.length > 0;
  const peak = Math.max(
    1,
    ...(filteredMode ? [] : series.map((item) => item.totalCalls)),
    ...(multi ? lines.flatMap((l) => l.counts) : []),
  );
  const denom = Math.max(1, series.length - 1);
  const points = series.map(({ totalCalls }, i) => ({
    x: 4 + (i * 192) / denom,
    y: 38 - (totalCalls * 32) / peak,
  }));
  const multiPaths = useMemo(
    () =>
      lines.map((line) => {
        const pts = line.counts.map((c, i) => ({
          x: 4 + (i * 192) / denom,
          y: 38 - (c * 32) / peak,
        }));
        return { spec: line.spec, counts: line.counts, pts, d: curve(pts) };
      }),
    [lines, denom, peak],
  );
  const path = curve(points);
  const active = hover !== undefined ? series[hover] : undefined;
  const activeCount =
    hover !== undefined
      ? filteredMode
        ? lines.reduce((acc, l) => acc + (l.counts[hover] ?? 0), 0)
        : (active?.totalCalls ?? 0)
      : 0;
  const point = points[hover ?? -1] ?? points.at(-1);
  const activeIndex = hover ?? series.length - 1;
  return (
    <span
      className="traffic-spark"
      aria-hidden
      onPointerLeave={() => setHover(undefined)}
      onPointerMove={(e) => {
        const { x, width } = e.currentTarget.getBoundingClientRect();
        setHover(
          Math.round(Math.min(1, Math.max(0, ((e.clientX - x) / width - 0.02) / 0.96)) * denom),
        );
      }}
    >
      <svg viewBox="0 0 200 44" preserveAspectRatio="none">
        <defs>
          <LineGradient id={id} />
          <linearGradient id={id + "fill"} x1="0" x2="0" y1="0" y2="1">
            <stop stopColor="var(--line-end)" stopOpacity=".29" />
            <stop offset="1" stopColor="var(--line-start)" stopOpacity="0" />
          </linearGradient>
        </defs>
        {multi ? (
          <>
            {multiPaths.map((line) => {
              const pt = line.pts[activeIndex];
              return (
                <g key={line.spec.key}>
                  <path
                    d={line.d}
                    stroke={line.spec.cssVar}
                    strokeWidth="2"
                    vectorEffect="non-scaling-stroke"
                    fill="none"
                  />
                  {pt && (
                    <circle
                      cx={pt.x}
                      cy={pt.y}
                      r="3"
                      fill={line.spec.cssVar}
                      stroke="var(--panel-solid)"
                      strokeWidth="1.2"
                    />
                  )}
                </g>
              );
            })}
          </>
        ) : (
          <>
            <path d={path + " L196 44 H4 Z"} fill={`url(#${id}fill)`} />
            <path d={path} stroke={`url(#${id})`} strokeWidth="2" vectorEffect="non-scaling-stroke" fill="none" />
            {point && (
              <circle
                cx={point.x}
                cy={point.y}
                r="3.5"
                fill="var(--line-end)"
                stroke="var(--panel-solid)"
                strokeWidth="1.5"
              />
            )}
          </>
        )}
      </svg>
      {active && (
        <span className="traffic-spark-tip">
          <span>
            {label(active.bucket, interval, true)} · {activeCount.toLocaleString()}
          </span>
          {multi &&
            multiPaths
              .filter((line) => (line.counts[hover ?? 0] ?? 0) > 0)
              .map((line) => (
                <span key={line.spec.key} className="traffic-spark-tip-row">
                  <span style={{ color: line.spec.cssVar }}>{line.spec.shortLabel}</span>
                  <b>{(line.counts[hover ?? 0] ?? 0).toLocaleString()}</b>
                </span>
              ))}
        </span>
      )}
    </span>
  );
}

const intervals = { hour: "Hourly", day: "Daily", month: "Monthly", year: "Yearly" };
const compact = new Intl.NumberFormat(undefined, { notation: "compact", maximumFractionDigits: 1 });

function scale(max: number) {
  const power = 10 ** Math.floor(Math.log10(Math.max(max / 4, 1)));
  return (
    power *
    ([1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10].find((n) => n * power >= max / 4 && Number.isInteger(n * power)) ??
      10)
  );
}

type Props = {
  drill: (bucket:string)=>void;
  series: CallBucket[];
  serviceSeries?: ServiceSeriesPoint[];
  seriesKeys?: ServiceSeriesKey[];
  interval: Interval;
};

function CallPlot({
  drill,
  series,
  interval,
  lines,
}: {
  series: CallBucket[];
  interval: Interval;
  drill: Props["drill"];
  lines: PlottedLine[];
}) {
  const id = useId();
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(700);
  const [hover, setHover] = useState<number>();
  useLayoutEffect(() => {
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width));
    observer.observe(ref.current!);
    return () => observer.disconnect();
  }, []);

  const multi = lines.length > 0;
  const max = Math.max(
    1,
    ...series.map((item) => item.totalCalls),
    ...(multi ? lines.flatMap((l) => l.counts) : []),
  );
  const tick = scale(max);
  const rows = Math.min(4, Math.max(1, Math.ceil(max / tick)));
  const top = 14,
    bottom = 194,
    left = 46;
  const plotWidth = Math.max(width - left - 15, 1);
  const slot = plotWidth / Math.max(1, series.length);
  const bar = Math.min(52, slot * 0.59);
  const y = (v: number) => bottom - (v / (tick * rows)) * (bottom - top);
  const points = series.map((b, i) => ({ x: left + slot * (i + 0.5), y: y(b.totalCalls) }));
  const linePaths = useMemo(
    () =>
      lines.map((line) => {
        const pts = line.counts.map((c, i) => ({
          x: left + slot * (i + 0.5),
          y: y(c),
        }));
        return { spec: line.spec, counts: line.counts, pts, d: curve(pts) };
      }),
    [lines, left, slot, tick, rows],
  );
  const selected = hover === undefined ? undefined : series[hover];
  const position = hover === undefined ? undefined : points[hover];
  const numLabels = Math.max(2, Math.min(series.length, Math.floor(plotWidth / 76)));
  const labels = new Set(
    Array.from({ length: numLabels }, (_, i) => Math.round((i * (series.length - 1)) / (numLabels - 1))),
  );
  function inspect(e: PointerEvent<HTMLDivElement>) {
    const x = e.clientX - e.currentTarget.getBoundingClientRect().left - left;
    setHover(Math.max(0, Math.min(series.length - 1, Math.floor(x / slot))));
  }
  const value = selected ?? series.at(-1)!;
  const incoming = lines.find(line=>line.spec.key==="wati_events");
  const peakCounts=series.map((item,i)=>Math.max(item.totalCalls,...lines.map(line=>line.counts[i]??0)));
  return (
    <div
      className="traffic-plot"
      data-peak-x={points[peakCounts.indexOf(Math.max(...peakCounts))]?.x}
      ref={ref}
      onClick={()=>drill(value.bucket)}
      title="Click or press Enter to filter this interval"
      role="slider"
      tabIndex={0}
      aria-label={intervals[interval] + " API calls"}
      aria-valuemin={1}
      aria-valuemax={series.length}
      aria-valuenow={hover === undefined ? series.length : hover + 1}
      aria-valuetext={`${label(value.bucket, interval)}, ${value.totalCalls} gateway calls, ${value.successCalls} succeeded, ${value.failedCalls} failed${incoming?", "+incoming.counts[hover??series.length-1]+" incoming events":""}`}
      onFocus={() => setHover((h) => h ?? series.length - 1)}
      onBlur={() => setHover(undefined)}
      onKeyDown={(e) => {
        const current = hover ?? series.length - 1;
        if(e.key==="Enter" || e.key===" ") drill(value.bucket);
        else if (e.key === "ArrowLeft" || e.key === "ArrowDown") setHover(Math.max(0, current - 1));
        else if (e.key === "ArrowRight" || e.key === "ArrowUp")
          setHover(Math.min(series.length - 1, current + 1));
        else if (e.key === "Home") setHover(0);
        else if (e.key === "End") setHover(series.length - 1);
        else return;
        e.preventDefault();
      }}
      onPointerMove={inspect}
      onPointerDown={inspect}
      onPointerLeave={(e) => {
        if (e.pointerType !== "touch") setHover(undefined);
      }}
    >
      <svg className="traffic-svg" width={width} height={230} aria-hidden>
        <defs>
          <LineGradient id={id} />
          {["success", "failed"].map((color) => (
            <linearGradient key={color} id={id + color} x1="0" x2="0" y1="0" y2="1">
              <stop stopColor={`var(--${color}-bar)`} stopOpacity=".94" />
              <stop
                offset="1"
                stopColor={`var(--${color}-base)`}
                stopOpacity={color === "success" ? ".34" : ".85"}
              />
            </linearGradient>
          ))}
        </defs>
        {Array.from({ length: rows + 1 }, (_, i) => (
          <g key={i}>
            <line
              x1={left}
              x2={left + plotWidth}
              y1={y(i * tick)}
              y2={y(i * tick)}
              stroke="var(--border-strong)"
              strokeDasharray={i ? "3 5" : undefined}
            />
            <text x={left - 10} y={y(i * tick) + 4} textAnchor="end">
              {compact.format(i * tick)}
            </text>
          </g>
        ))}
        {position && (
          <line
            x1={position.x}
            x2={position.x}
            y1={top}
            y2={bottom}
            stroke="var(--line-end)"
            strokeOpacity=".13"
            strokeWidth={Math.min(68, slot)}
          />
        )}
        {points.map(({ x, y: high }, i) => {
          const point = series[i];
          const split = y(point.failedCalls);
          const cap = Math.min(6, bar * 0.23, (split - high) / 2);
          return (
            <g key={point.bucket}>
              {point.successCalls > 0 && (
                <rect
                  x={x - bar / 2}
                  width={bar}
                  y={high}
                  height={split - high}
                  rx={cap}
                  fill={`url(#${id}success)`}
                  opacity={lines.length > 1 ? 0.36 : 0.72}
                />
              )}
              {point.failedCalls > 0 && (
                <rect
                  x={x - bar / 2}
                  width={bar}
                  y={split}
                  height={bottom - split}
                  rx={Math.min(4, bar * 0.23)}
                  fill={`url(#${id}failed)`}
                  opacity={lines.length > 1 ? 0.5 : 0.85}
                />
              )}
              {labels.has(i) && (
                <text x={Math.min(width - 23, x)} y={218} textAnchor="middle">
                  {label(point.bucket, interval, true)}
                </text>
              )}
            </g>
          );
        })}
        {multi ? (
          linePaths.map((line) => (
            <g key={line.spec.key}>
              <path
                d={line.d}
                stroke={line.spec.cssVar}
                strokeWidth="2.5"
                fill="none"
                strokeLinejoin="round"
              />
              {line.pts.map(
                ({ x, y: py }, i) =>
                  (slot >= 24 || hover === i) && (
                    <circle
                      key={i}
                      cx={x}
                      cy={py}
                      r={hover === i ? 5 : 3}
                      stroke={line.spec.cssVar}
                      fill="var(--panel-solid)"
                      strokeWidth="2"
                    />
                  ),
              )}
            </g>
          ))
        ) : (
          <>
            <path d={curve(points)} stroke={`url(#${id})`} strokeWidth="2.5" fill="none" strokeLinejoin="round" />
            {points.map(
              ({ x, y }, i) =>
                (slot >= 24 || hover === i) && (
                  <circle
                    key={i}
                    cx={x}
                    cy={y}
                    r={hover === i ? 5 : 3}
                    stroke="var(--line-end)"
                    fill="var(--panel-solid)"
                    strokeWidth="2"
                  />
                ),
            )}
          </>
        )}
      </svg>
      {selected && position && (
        <div
          className="traffic-tip"
          style={{
            left: Math.max(
              0,
              Math.min(width - 200, position.x < width / 2 ? position.x + 12 : position.x - 210),
            ),
          }}
        >
          <strong>{label(selected.bucket, interval)}</strong>
          <span>
            Gateway calls <b>{selected.totalCalls.toLocaleString()}</b>
          </span>
          <span className="traffic-green">
            Succeeded <b>{selected.successCalls.toLocaleString()}</b>
          </span>
          <span className="traffic-red">
            Failed <b>{selected.failedCalls.toLocaleString()}</b>
          </span>
          {multi &&
            hover !== undefined &&
            linePaths
              .filter((line) => linePaths.length <= 2 || (line.counts[hover] ?? 0) > 0)
              .map((line) => (
                <span key={line.spec.key}>
                  <span style={{ color: line.spec.cssVar }}>{line.spec.label}</span>
                  <b>{(line.counts[hover] ?? 0).toLocaleString()}</b>
                </span>
              ))}
        </div>
      )}
    </div>
  );
}

export function CallChart({
  drill,
  series,
  serviceSeries,
  seriesKeys,
  interval,
  shared,
}: Props & { shared?: boolean }) {
  const [table, setTable] = useState(false);
  const lines = useMemo(
    () => buildPlottedLines(series, serviceSeries, seriesKeys),
    [series, serviceSeries, seriesKeys],
  );
  const incoming=lines.find(line=>line.spec.key==="wati_events");
  const hasData = series.some((b) => b.totalCalls) || lines.some((l) => l.total > 0);
  return (
    <>
      <div className="traffic-legend">
        {lines.length > 0 ? (
          lines.map(({ spec }) => (
            <span
              key={spec.key}
              className="traffic-series-item"
              style={{ "--series-color": spec.cssVar } as CSSProperties}
            >
              {spec.label}
            </span>
          ))
        ) : (
          <span className="traffic-line">
            {shared ? (
              <SharedElement name="traffic-label-daily" when="traffic" motion="shared-label">
                <em className="traffic-legend-label">{intervals[interval]} calls</em>
              </SharedElement>
            ) : (
              `${intervals[interval]} calls`
            )}
          </span>
        )}
        {series.some(b=>b.totalCalls>0)&&<>
        <span className="traffic-success">Succeeded</span>
        <span className="traffic-failed">Failed</span></>}
        <button
          className="traffic-icon"
          onClick={() => setTable((current) => !current)}
          aria-label={table ? "Show call chart" : "Show call counts as a table"}
          title={table ? "Show chart" : "Show data table"}
        >
          {table ? <ChartSpline size={16} /> : <Table2 size={16} />}
        </button>
      </div>
      {table ? (
        <div className="traffic-scroll">
          <table className="traffic-table traffic-periods">
            <thead>
              <tr>
                <th>Period</th>
                {incoming && <th>Incoming events</th>}
                <th>Gateway calls</th>
                <th>Succeeded</th>
                <th>Failed</th>
                <th>Success rate</th>
              </tr>
            </thead>
            <tbody>
              {series.map((b,i) => (
                <tr key={b.bucket}>
                  <td>{label(b.bucket, interval)}</td>
                  {incoming&&<td data-label="Incoming events">{incoming.counts[i]}</td>}
                  <td data-label="Calls">{b.totalCalls.toLocaleString()}</td>
                  <td data-label="Succeeded" className="traffic-green">
                    {b.successCalls.toLocaleString()}
                  </td>
                  <td data-label="Failed" className="traffic-red">
                    {b.failedCalls.toLocaleString()}
                  </td>
                  <td data-label="Success rate">{successRate(b)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : hasData ? (
        <CallPlot drill={drill} series={series} interval={interval} lines={lines} />
      ) : (
        <p className="traffic-message">
          No activity in this period. Try another range or clear a filter.
        </p>
      )}
    </>
  );
}
