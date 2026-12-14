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

const proxy = {
  "^/status/gateway$": readiness("gateway", 2008),
  "^/status/management-api$": readiness("management-api", 3008),
};

export default defineConfig({
  plugins: [react()],
  server: {
    host: "0.0.0.0",
    port: 1008,
    strictPort: true,
    cors: false,
    proxy,
  },
  preview: { port: 1008, strictPort: true, cors: false, proxy },
});
