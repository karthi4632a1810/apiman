import { useState, type FormEvent } from "react";
import { CircleAlert, Eye, EyeOff, LockKeyhole } from "lucide-react";
import iconUrl from "./assets/icon.png";
import type { AuthFailure } from "./auth";
import { ThemeToggle } from "./ThemeToggle";

type LoginViewProps = {
  busy: boolean;
  error: AuthFailure | null;
  notice: string | null;
  onLogin: (email: string, password: string) => Promise<boolean>;
};

export function LoginView({ busy, error, notice, onLogin }: LoginViewProps) {
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [validationError, setValidationError] = useState<string | null>(null);

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmedEmail = email.trim();
    if (!trimmedEmail || !trimmedEmail.includes("@")) {
      setValidationError("Enter a valid administrator email address.");
      return;
    }
    if (!password) {
      setValidationError("Enter your password.");
      return;
    }
    setValidationError(null);
    await onLogin(trimmedEmail, password);
  }

  const alertMessage = validationError ?? error?.message;

  return (
    <main className="auth-shell">
      <ThemeToggle />
      <section className="auth-card" aria-labelledby="auth-title">
        <div className="auth-brand">
          <div className="auth-badge" aria-hidden>
            <img src={iconUrl} alt="" />
          </div>
          <div>
            <p className="auth-eyebrow">APIMAN Control Plane</p>
            <h1 id="auth-title">Sign in</h1>
          </div>
        </div>
        <p className="auth-subtitle">
          Authenticate with a management account to view service health and control-plane status.
        </p>

        {notice && !alertMessage && (
          <div className="auth-notice" role="status">
            {notice}
          </div>
        )}

        {alertMessage && (
          <div className="auth-alert" role="alert">
            <CircleAlert size={16} aria-hidden />
            <div>
              <p>{alertMessage}</p>
              {error?.requestId && (
                <small className="auth-request-id">Request ID: {error.requestId}</small>
              )}
            </div>
          </div>
        )}

        <form className="auth-form" onSubmit={handleSubmit} noValidate>
          <div className="field">
            <label htmlFor="email">Email</label>
            <input
              id="email"
              name="email"
              type="email"
              autoComplete="username"
              spellCheck={false}
              enterKeyHint="next"
              required
              disabled={busy}
              value={email}
              onChange={(event) => setEmail(event.target.value)}
            />
          </div>

          <div className="field">
            <label htmlFor="current-password">Password</label>
            <div className="password-wrap">
              <input
                id="current-password"
                name="password"
                type={showPassword ? "text" : "password"}
                autoComplete="current-password"
                enterKeyHint="done"
                required
                disabled={busy}
                value={password}
                onChange={(event) => setPassword(event.target.value)}
              />
              <button
                type="button"
                className="password-toggle"
                aria-label={showPassword ? "Hide password" : "Show password"}
                aria-pressed={showPassword}
                disabled={busy}
                onClick={() => setShowPassword((prev) => !prev)}
              >
                {showPassword ? <EyeOff size={16} aria-hidden /> : <Eye size={16} aria-hidden />}
              </button>
            </div>
          </div>

          <button type="submit" className="auth-submit" disabled={busy}>
            <LockKeyhole size={16} aria-hidden />
            {busy ? "Signing in…" : "Sign in"}
          </button>
        </form>
      </section>
    </main>
  );
}
