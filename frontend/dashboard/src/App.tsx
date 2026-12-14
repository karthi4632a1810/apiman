import { Activity, ArrowUpRight, Blocks, KeyRound, Layers3, RadioTower, ShieldCheck, Zap } from "lucide-react";
const metrics = [
  { label:"API requests", value:"—", note:"Awaiting gateway traffic", icon:Activity },
  { label:"Active applications", value:"0", note:"No applications registered", icon:Blocks },
  { label:"Provider connections", value:"0", note:"Credentials not configured", icon:RadioTower },
  { label:"Requests blocked", value:"—", note:"Policy engine not enabled", icon:ShieldCheck },
];
const services = [
  { name:"Gateway", detail:"Public API traffic", status:"Foundation ready" },
  { name:"Management API", detail:"Control plane", status:"Foundation ready" },
  { name:"Usage worker", detail:"Async metering pipeline", status:"Scaffolded" },
];
export default function App() {
  return <main className="shell">
    <aside className="sidebar">
      <a className="brand" href="#"><span className="brand-mark"><Layers3 size={19}/></span><span>APIMAN<small>API CONTROL PLANE</small></span></a>
      <div className="nav-label">WORKSPACE</div>
      <a className="nav-item active" href="#"><Activity size={17}/> Overview</a>
      <a className="nav-item" href="#"><Blocks size={17}/> Applications</a>
      <a className="nav-item" href="#"><KeyRound size={17}/> API keys</a>
      <a className="nav-item" href="#"><RadioTower size={17}/> Providers</a>
      <a className="nav-item" href="#"><ShieldCheck size={17}/> Policies</a>
      <div className="sidebar-bottom"><span className="status-dot"/> Development environment</div>
    </aside>
    <section className="content">
      <header className="topbar"><div><span className="eyebrow">CONTROL PLANE / OVERVIEW</span><h1>Good morning.</h1><p>Your API infrastructure, in one place.</p></div><button className="env-button">Development <span>⌄</span></button></header>
      <section className="hero"><div><span className="hero-kicker"><Zap size={14}/> APIMAN FOUNDATION</span><h2>One gateway.<br/><em>Every API.</em></h2><p>Centralize provider credentials, control application access, and understand every API request.</p><button className="primary-button">Explore architecture <ArrowUpRight size={16}/></button></div><div className="hero-art"><div className="orbit orbit-one"/><div className="orbit orbit-two"/><div className="core"><Layers3 size={34}/></div><span className="orbit-tag tag-top">AUTH</span><span className="orbit-tag tag-right">ROUTE</span><span className="orbit-tag tag-bottom">METER</span></div></section>
      <div className="section-heading"><div><span className="eyebrow">LIVE PLATFORM</span><h3>System overview</h3></div><span className="muted">Metrics appear when services are connected</span></div>
      <section className="metrics">{metrics.map(({label,value,note,icon:Icon})=><article className="metric-card" key={label}><div className="metric-top"><span>{label}</span><Icon size={17}/></div><strong>{value}</strong><small>{note}</small></article>)}</section>
      <div className="section-heading service-heading"><div><span className="eyebrow">RUNTIME</span><h3>Core services</h3></div><span className="live-label"><i/> Local foundation</span></div>
      <section className="service-list">{services.map(service=><article className="service-row" key={service.name}><div className="service-icon"><RadioTower size={17}/></div><div className="service-copy"><strong>{service.name}</strong><small>{service.detail}</small></div><span className="service-status">{service.status}</span></article>)}</section>
      <footer>APIMAN <span>·</span> API Management &amp; Intelligence Platform <span className="footer-right">Phase 1 · Foundation</span></footer>
    </section>
  </main>;
}
