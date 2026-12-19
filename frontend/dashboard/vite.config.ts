import { defineConfig, type ProxyOptions } from "vite";
import react from "@vitejs/plugin-react";

// Server-side only. Neither browser input nor a URL parameter selects the target.
function readiness(service: "gateway" | "management-api", port: number): ProxyOptions {
  const host = process.env.APIMAN_DASHBOARD_NETWORK === "compose" ? service : "127.0.0.1";
  return {
    target: `http://${host}:${port}`,
    changeOrigin: true,
    rewrite: () => "/health/ready",
    proxyTimeout: 4000,
    bypass: (req) =>
      req.method === "GET" &&
      !req.headers["transfer-encoding"] &&
      !Number(req.headers["content-length"] ?? 0)
        ? undefined
        : false,
    configure(proxy) {
      proxy.on("proxyReq", (request) => {
        for (const key of request.getHeaderNames()) {
          if (!["host", "accept", "x-correlation-id"].includes(key)) request.removeHeader(key);
        }
      });
    },
  };
}

function managementApi(): ProxyOptions {
  const host =
    process.env.APIMAN_DASHBOARD_NETWORK === "compose" ? "management-api" : "127.0.0.1";
  const allowed = new Set([
    "host",
    "accept",
    "content-type",
    "content-length",
    "cookie",
    "origin",
    "referer",
    "sec-fetch-site",
    "x-csrf-token",
    "x-correlation-id",
  ]);
  return {
    target: `http://${host}:3008`,
    ws: true,
    changeOrigin: false,
    proxyTimeout: 10000,
    configure(proxy) {
      proxy.on("proxyReq", (request) => {
        for (const key of request.getHeaderNames()) {
          if (!allowed.has(key)) request.removeHeader(key);
        }
      });
    },
  };
}

const allowedHosts = process.env.APIMAN_DASHBOARD_ALLOWED_HOSTS
  ?.split(",")
  .map((host) => host.trim())
  .filter(Boolean);

const proxy = {
  "^/status/gateway$": readiness("gateway", 2008),
  "^/status/management-api$": readiness("management-api", 3008),
  "^/api/v1/": managementApi(),
};

export default defineConfig({
  plugins: [react()],
  server: {
    host: "0.0.0.0",
    port: 1008,
    strictPort: true,
    cors: false,
    ...(allowedHosts?.length ? { allowedHosts } : {}),
    proxy,
  },
  preview: {
    host: "0.0.0.0",
    port: 1008,
    strictPort: true,
    cors: false,
    ...(allowedHosts?.length ? { allowedHosts } : {}),
    proxy,
  },
});
