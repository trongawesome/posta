// Settings → Notifications (Additions 0.12): desktop notifications and,
// with the person's own mail server, emails, for the same four events.

import { useEffect, useState } from "react";
import { Bell } from "lucide-react";
import * as api from "../lib/api";
import type { EmailSettings, NoticeKinds, NotificationSettings as Settings, SmtpSecurity } from "../lib/types";
import { Button, ErrorNote, Modal, ModalHeader, Spinner, TextField, Toggle, useToast } from "../components/ui";
import { SettingsSection } from "./AppearanceSettings";

const KINDS: { key: keyof NoticeKinds; label: string; description: string }[] = [
  { key: "failed", label: "A post couldn’t be sent", description: "With what went wrong." },
  { key: "attention", label: "A post needs you", description: "It was due while Posta wasn’t running, or Posta can’t tell whether it went out." },
  { key: "reconnect", label: "A channel needs reconnecting", description: "Posta was signed out, so its posts can’t go out." },
  { key: "published", label: "A post went out", description: "When many go out at once, you get one notification for all of them." },
];

const anyOn = (k: NoticeKinds) => k.published || k.failed || k.attention || k.reconnect;

const EMPTY_EMAIL: EmailSettings = { host: "", port: 0, security: "starttls", username: "", password: "", from: "", to: "" };

const SECURITY: { value: SmtpSecurity; label: string; port: number }[] = [
  { value: "starttls", label: "STARTTLS (usually port 587)", port: 587 },
  { value: "tls", label: "TLS (usually port 465)", port: 465 },
  { value: "none", label: "None (not recommended)", port: 25 },
];

export function NotificationSettings() {
  const toast = useToast();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [asking, setAsking] = useState<Settings | null>(null);
  const [email, setEmail] = useState<EmailSettings | null | undefined>(undefined);

  useEffect(() => {
    Promise.all([api.notificationSettings(), api.emailSettings()])
      .then(([s, e]) => {
        setSettings(s);
        setEmail(e);
      })
      .catch((e: Error) => setError(e.message));
  }, []);

  const save = async (next: Settings) => {
    const before = settings;
    setSettings(next);
    setError(null);
    try {
      setSettings(await api.setNotificationSettings(next));
    } catch (e) {
      setSettings(before);
      setError((e as Error).message);
    }
  };

  const changeDesktop = (key: keyof NoticeKinds, on: boolean) => {
    if (!settings) return;
    const next = { ...settings, desktop: { ...settings.desktop, [key]: on } };
    // The first one turned on: say what happens before the computer asks.
    if (on && !anyOn(settings.desktop)) setAsking(next);
    else void save(next);
  };

  const confirmDesktop = async () => {
    if (!asking) return;
    const next = asking;
    setAsking(null);
    await save(next);
    try {
      await api.sendTestNotification();
      toast("Sent a test notification");
    } catch (e) {
      setError(`Couldn’t show a notification. ${(e as Error).message} Check that notifications for Posta are allowed in your computer’s settings.`);
    }
  };

  const changeEmail = (key: keyof NoticeKinds, on: boolean) => {
    if (!settings) return;
    void save({ ...settings, email: { ...settings.email, [key]: on } });
  };

  if (!settings) {
    return error ? <ErrorNote message={error} /> : <Spinner />;
  }

  return (
    <>
      <SettingsSection
        title="Desktop notifications"
        description="Posta can tell you in a notification when something happens to your posts. Click one to open the post. Posta has to be running, even in the background."
      >
        <div className="flex flex-col gap-4">
          {KINDS.map((k) => (
            <Toggle key={k.key} label={k.label} description={k.description} checked={settings.desktop[k.key]} onChange={(on) => changeDesktop(k.key, on)} />
          ))}
        </div>
        {anyOn(settings.desktop) && (
          <div className="mt-4">
            <Button
              size="sm"
              onClick={() =>
                api
                  .sendTestNotification()
                  .then(() => toast("Sent a test notification"))
                  .catch((e: Error) => setError(e.message))
              }
            >
              Send a test notification
            </Button>
          </div>
        )}
        {error && (
          <div className="mt-3">
            <ErrorNote message={error} />
          </div>
        )}
      </SettingsSection>

      <SettingsSection
        title="Email"
        description="Posta can also email you, through your own mail account. Your password is kept in this computer’s keychain."
      >
        {email === undefined ? (
          <Spinner />
        ) : (
          <EmailForm
            saved={email}
            onSaved={(e) => setEmail(e)}
            kinds={settings.email}
            onKind={changeEmail}
            onForget={async () => {
              await api.clearEmailSettings();
              setEmail(null);
              if (anyOn(settings.email)) await save({ ...settings, email: { published: false, failed: false, attention: false, reconnect: false } });
              toast("Email settings removed");
            }}
          />
        )}
      </SettingsSection>

      {asking && (
        <Modal label="Turn on notifications" onClose={() => setAsking(null)} className="w-[420px]">
          <ModalHeader title="Turn on notifications" onClose={() => setAsking(null)} />
          <div className="flex flex-col gap-3 px-5 py-4">
            <span className="flex h-9 w-9 items-center justify-center rounded-full bg-hover text-ink" aria-hidden>
              <Bell size={16} />
            </span>
            <p>Posta will send you a test notification now. Your computer may ask whether Posta can show notifications: choose Allow.</p>
            <p className="text-muted">If you said no before, turn them on for Posta in your computer’s notification settings.</p>
          </div>
          <div className="flex justify-end gap-2 border-t border-line px-5 py-3">
            <Button onClick={() => setAsking(null)}>Not now</Button>
            <Button variant="primary" onClick={() => void confirmDesktop()}>
              Turn on
            </Button>
          </div>
        </Modal>
      )}
    </>
  );
}

function EmailForm({
  saved,
  onSaved,
  kinds,
  onKind,
  onForget,
}: {
  saved: EmailSettings | null;
  onSaved: (e: EmailSettings) => void;
  kinds: NoticeKinds;
  onKind: (key: keyof NoticeKinds, on: boolean) => void;
  onForget: () => Promise<void>;
}) {
  const toast = useToast();
  const [form, setForm] = useState<EmailSettings>(() => ({ ...EMPTY_EMAIL, ...(saved ?? {}), password: "" }));
  const [editing, setEditing] = useState(!saved);
  const [busy, setBusy] = useState<"save" | "test" | "forget" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const set = (patch: Partial<EmailSettings>) => setForm((f) => ({ ...f, ...patch }));

  const run = async (what: "save" | "test" | "forget", f: () => Promise<void>) => {
    setBusy(what);
    setError(null);
    try {
      await f();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(null);
    }
  };

  if (saved && !editing) {
    return (
      <div className="flex flex-col gap-4">
        <div className="flex items-start justify-between gap-4 rounded-[8px] border border-line px-4 py-3">
          <div className="min-w-0">
            <p className="font-medium">Emails go to {saved.to}</p>
            <p className="mt-0.5 truncate text-muted">
              From {saved.from}, through {saved.host}:{saved.port}
            </p>
          </div>
          <div className="flex shrink-0 gap-2">
            <Button size="sm" busy={busy === "test"} onClick={() => void run("test", async () => toast(`Sent a test email to ${await api.sendTestEmail(null)}`))}>
              Send test
            </Button>
            <Button size="sm" onClick={() => setEditing(true)}>
              Change
            </Button>
          </div>
        </div>
        {error && <ErrorNote message={error} />}
        <div className="flex flex-col gap-4">
          {KINDS.map((k) => (
            <Toggle key={k.key} label={k.label} description={k.description} checked={kinds[k.key]} onChange={(on) => onKind(k.key, on)} />
          ))}
        </div>
      </div>
    );
  }

  return (
    <form
      className="flex max-w-[440px] flex-col gap-4"
      onSubmit={(e) => {
        e.preventDefault();
        void run("save", async () => {
          const s = await api.setEmailSettings(form);
          onSaved(s);
          setForm({ ...s, password: "" });
          setEditing(false);
          toast("Email settings saved");
        });
      }}
    >
      <TextField label="Mail server" value={form.host} onChange={(host) => set({ host })} placeholder="smtp.example.com" hint="Your email provider lists it as the SMTP or outgoing server." />
      <div className="flex gap-3">
        <div className="flex flex-1 flex-col gap-1.5">
          <label htmlFor="smtp-security" className="text-[13px] font-medium">
            Security
          </label>
          <select
            id="smtp-security"
            value={form.security}
            onChange={(e) => set({ security: e.target.value as SmtpSecurity, port: 0 })}
            className="h-9 rounded-[8px] border border-line-strong bg-surface px-2 outline-none focus:border-ink"
          >
            {SECURITY.map((s) => (
              <option key={s.value} value={s.value}>
                {s.label}
              </option>
            ))}
          </select>
        </div>
        <div className="w-[96px]">
          <TextField
            label="Port"
            value={form.port ? String(form.port) : ""}
            onChange={(v) => set({ port: Number(v.replace(/\D/g, "")) || 0 })}
            placeholder={String(SECURITY.find((s) => s.value === form.security)?.port ?? "")}
          />
        </div>
      </div>
      <TextField label="User name" value={form.username} onChange={(username) => set({ username })} placeholder="Often your email address" />
      <TextField
        label="Password"
        kind="password"
        value={form.password}
        onChange={(password) => set({ password })}
        hint={saved?.passwordSaved ? "Leave empty to keep the saved password." : "Some providers (Gmail, iCloud, Outlook) need an app password made for Posta."}
      />
      <TextField label="Send from" value={form.from} onChange={(from) => set({ from })} placeholder="you@example.com" />
      <TextField label="Send to" value={form.to} onChange={(to) => set({ to })} placeholder="you@example.com" />
      {error && <ErrorNote message={error} />}
      <div className="flex flex-wrap gap-2">
        <Button type="submit" variant="primary" busy={busy === "save"}>
          Save
        </Button>
        <Button busy={busy === "test"} onClick={() => void run("test", async () => toast(`Sent a test email to ${await api.sendTestEmail(form)}`))}>
          Send test
        </Button>
        {saved && <Button onClick={() => setEditing(false)}>Cancel</Button>}
        {saved && (
          <Button variant="ghost" busy={busy === "forget"} onClick={() => void run("forget", onForget)}>
            Forget email settings
          </Button>
        )}
      </div>
    </form>
  );
}
