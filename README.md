# APIMAN

**Unified API Management & Intelligence Platform**

APIMAN is an API management platform for registering, securing, routing, observing, and governing APIs from one place. It is designed around a clear separation between the **control plane** (configuration and administration) and the **data plane** (request processing).

> **Project status:** Initial project setup. The architecture and roadmap below describe the intended product; implementation status will be updated as features are built.

## Vision

Provide engineering teams with one platform to manage API services, gateway routes, consumers, credentials, access policies, traffic limits, documentation, and operational insights.

## Planned capabilities

- **API registry:** Organize API services, endpoints, environments, and versions.
- **Gateway routing:** Route requests by host, path, method, and configured rules.
- **Authentication:** Support API keys and JWT first, with OAuth 2.0 planned.
- **Traffic policies:** Configure rate limits, quotas, timeouts, and request-size limits.
- **Access management:** Organizations, teams, roles, permissions, and audit history.
- **Observability:** Request volume, status codes, latency percentiles, error rates, and service health.
- **Developer portal:** Publish OpenAPI documentation and let consumers discover and subscribe to APIs.
- **Webhooks:** Manage event subscriptions, delivery attempts, and retry history.
- **AI assistance:** Help explain API failures, summarize traffic patterns, and recommend operational improvements.

## Architecture

APIMAN is intended to use three main parts:

1. **Control plane** — management API and dashboard for services, routes, credentials, users, and policies.
2. **Data plane** — gateway instances that validate requests, apply policies, and proxy traffic to upstream services.
3. **Analytics pipeline** — asynchronous collection and aggregation of gateway telemetry.

```text
Clients
  |
  v
API Gateway (Data Plane)
  |-- Authentication and authorization
  |-- Rate limiting and traffic policies
  |-- Routing and upstream proxying
  |
  v
Upstream API Services

Management Dashboard
  |
  v
Control Plane API
  |-- API Registry and Route Configuration
  |-- Organizations, Teams, Roles
  |-- Consumers, Keys, Subscriptions
  |-- Policy and Gateway Management
  |
  +---- PostgreSQL
  +---- Redis

Gateway Telemetry
  |
  v
Message Queue / Analytics Pipeline
  |
  v
ClickHouse / Monitoring
```

The control plane and data plane should be independently deployable. Gateway instances should consume versioned configuration and continue serving safely during temporary control-plane outages.

## Proposed technology stack

| Layer | Initial choice |
|---|---|
| Frontend | React + Vite |
| UI styling | Tailwind CSS |
| Backend API | Node.js + Fastify |
| Primary database | PostgreSQL |
| Cache and distributed counters | Redis |
| Event transport | RabbitMQ |
| Analytics store | ClickHouse |
| API specification | OpenAPI |
| Telemetry | OpenTelemetry |
| Monitoring | SigNoz |
| Packaging and deployment | Docker / Docker Compose |
| Edge reverse proxy | Nginx |

These are proposed choices, not a claim that all components are already implemented. The gateway runtime will be evaluated separately for performance, isolation, and operational safety.

## Initial data domains

The first database design is expected to cover:

- Organizations and users
- Teams, roles, and permissions
- API services, routes, and versions
- Consumers and API credentials
- Rate-limit and access policies
- Gateway instances and configuration revisions
- API subscriptions
- Webhook subscriptions and delivery attempts
- Audit events

High-volume request telemetry should be stored separately from transactional management data.

## Roadmap

### Phase 1 — Core management
- Project foundation and local development environment
- Authentication and role-based access control
- Organization and team management
- API service and route registry
- Initial gateway routing and reverse proxy
- API key creation, rotation, and revocation
- Basic rate limiting
- Docker Compose development setup

### Phase 2 — Gateway security and resilience
- JWT validation and OAuth 2.0 integration
- IP allowlists and denylists
- Request and response transformation
- Timeouts, retries, and circuit breakers
- Load balancing and gateway health
- Configuration versioning and gateway synchronization

### Phase 3 — Analytics and monitoring
- Gateway telemetry collection
- ClickHouse analytics pipeline
- Traffic and latency dashboards
- Error analysis and alerting
- Service health monitoring

### Phase 4 — Developer portal
- OpenAPI import and publishing
- Interactive API documentation
- Consumer registration and subscriptions
- Usage plans and quotas
- API version lifecycle management

### Phase 5 — AI intelligence
- API failure explanation and debugging assistance
- Traffic anomaly detection
- Usage summaries and trend analysis
- Policy and security recommendations

## Development principles

- Keep control-plane and data-plane responsibilities separate.
- Enforce tenant isolation at every applicable data-access boundary.
- Store secrets securely; never commit credentials or tokens.
- Hash API keys at rest and show plaintext credentials only at creation time.
- Make policy changes auditable and configuration changes versioned.
- Apply rate limits using distributed, well-defined semantics.
- Keep request logging asynchronous and avoid logging sensitive payloads by default.
- Test authorization, tenant isolation, and gateway failure modes.
- Document operational limits and security assumptions.

## Getting started

The implementation setup is not yet available. Setup instructions, environment variables, database migrations, and Docker commands will be added with Phase 1.

## Security

Do not commit API keys, passwords, private certificates, production environment files, or customer data. Use environment variables or a secrets manager for sensitive configuration. Report security issues privately to the repository maintainers rather than publishing exploit details.

## License

No license has been selected yet. Until a license is added, the repository should be treated as all rights reserved.
