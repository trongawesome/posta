// Settings → "Publish while your computer is off": the relay in the person's
// own Cloudflare account (0.19). The token goes to the core, which keeps it
// in the keychain; nothing here shows it again.

import { useEffect, useState, type ReactNode } from "react";
import { LinkSquare02Icon, Tick02Icon } from "../components/icons";
import * as api from "../lib/api";
import { PostaError } from "../lib/errors";
import { useStore } from "../lib/store";
import type { RelaySetupGuide, RelayStatus } from "../lib/types";
import { Button, ErrorNote, Spinner, TextField, Toggle, useToast } from "../components/ui";
import { coreMessage, errorText, t } from "../i18n";
import { formatDate, formatNumber, relativeTime } from "../i18n/format";

function Section({ title, description, children }: { title: string; description?: ReactNode; children: ReactNode }) {
  return (
    <section className="border-b border-line pb-8 not-first:pt-8 last:border-b-0">
      <h2 className="font-medium">{title}</h2>
      {description && <div className="mt-1 text-muted">{description}</div>}
      <div className="mt-4">{children}</div>
    </section>
  );
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex gap-4 py-1.5">
      <dt className="w-44 shrink-0 text-muted">{label}</dt>
      <dd className="min-w-0 flex-1 break-words">{children}</dd>
    </div>
  );
}

function Ok({ message }: { message: string }) {
  return (
    <div role="status" className="flex items-start gap-3 rounded-[8px] border border-ok-line bg-ok-bg px-3 py-2.5">
      <Tick02Icon size={14} className="mt-0.5 shrink-0 text-st-published" aria-hidden />
      <p className="min-w-0 flex-1 break-words text-ok-ink">{message}</p>
    </div>
  );
}

export function RelaySettings() {
  // Moves on every change, including posts handed over or results coming home.
  const { postsVersion } = useStore();
  const [status, setStatus] = useState<RelayStatus | null>(null);
  const [guide, setGuide] = useState<RelaySetupGuide | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    api
      .relayStatus()
      .then((s) => live && (setStatus(s), setLoadError(null)))
      .catch((e: Error) => live && setLoadError(errorText(e)));
    return () => {
      live = false;
    };
  }, [postsVersion]);
  useEffect(() => {
    api.relaySetupGuide().then(setGuide).catch(() => setGuide(null));
  }, []);

  const privacy = (
    <>
      <p>{t("relay.privacy1")}</p>
      <p className="mt-1">{t("relay.privacy2")}</p>
    </>
  );

  return (
    <Section title={t("relay.title")} description={privacy}>
      {loadError ? <ErrorNote message={loadError} /> : !status ? <Spinner /> : status.setUp ? <RelayRunning status={status} onStatus={setStatus} /> : <RelaySetup guide={guide} onStatus={setStatus} />}
    </Section>
  );
}

function RelaySetup({ guide, onStatus }: { guide: RelaySetupGuide | null; onStatus: (s: RelayStatus) => void }) {
  const toast = useToast();
  const { bucket } = useBucket();
  const [token, setToken] = useState("");
  const [account, setAccount] = useState("");
  const [askAccount, setAskAccount] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const connect = async () => {
    setBusy(true);
    setError(null);
    try {
      const s = await api.relayConnect(token.trim(), account.trim() || null);
      setToken("");
      onStatus(s);
      toast(t("relay.setUpToast"));
    } catch (e) {
      if (e instanceof PostaError && e.coded?.code === "cloudflare_many_accounts") setAskAccount(true);
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(e) => {
        e.preventDefault();
        if (token.trim()) void connect();
      }}
    >
      <ol className="flex list-decimal flex-col gap-1.5 ps-5">
        <li>{t("relay.step1")}</li>
        <li>{t("relay.step2")}</li>
        <li>{t("relay.step3")}</li>
        <li>{t("relay.step4")}</li>
      </ol>
      <div className="flex flex-wrap items-center gap-2">
        <Button onClick={() => guide && void api.openExternal(guide.tokenUrl)} disabled={!guide}>
          <LinkSquare02Icon size={14} aria-hidden />
          {t("relay.openTokenPage")}
        </Button>
        <p className="text-[12px] text-muted">{t("relay.permissions")}</p>
      </div>
      <TextField label={t("relay.token")} kind="password" value={token} onChange={setToken} hint={t("relay.tokenHint")} />
      {askAccount && <TextField label={t("relay.accountId")} value={account} onChange={setAccount} hint={t("relay.accountIdHint")} />}
      <p className="text-[12px] text-muted">{bucket ? t("relay.bucketReused", { bucket }) : t("relay.noBucket")}</p>
      {error && <ErrorNote message={error} />}
      <div className="flex items-center gap-2">
        <Button type="submit" variant="primary" busy={busy} disabled={!token.trim()}>
          {t("relay.setUp")}
        </Button>
        {busy && <p className="text-[12px] text-muted">{t("relay.settingUp")}</p>}
      </div>
      <p className="text-[12px] text-muted">{t("relay.freePlan")}</p>
    </form>
  );
}

/** The media bucket's name when it is a Cloudflare R2 bucket (the relay reuses it). */
function useBucket(): { bucket: string | null } {
  const [bucket, setBucket] = useState<string | null>(null);
  useEffect(() => {
    api
      .storageSettings()
      .then((s) => setBucket(s && s.endpoint.includes("r2.cloudflarestorage.com") ? s.bucket : null))
      .catch(() => setBucket(null));
  }, []);
  return { bucket };
}

function RelayRunning({ status, onStatus }: { status: RelayStatus; onStatus: (s: RelayStatus) => void }) {
  const toast = useToast();
  const [busy, setBusy] = useState<"check" | "update" | "remove" | "forget" | null>(null);
  const [note, setNote] = useState<{ ok: boolean; message: string } | null>(null);
  const [confirmRemove, setConfirmRemove] = useState(false);
  // "Forget this relay" is offered only once removing it the normal way failed.
  const [removeFailed, setRemoveFailed] = useState(false);
  const [confirmForget, setConfirmForget] = useState(false);

  const run = async (what: "check" | "update" | "remove") => {
    setBusy(what);
    setNote(null);
    try {
      if (what === "check") {
        const c = await api.relayCheck();
        onStatus(c.status);
        setNote(c.ok ? { ok: true, message: t("relay.checkOk") } : { ok: false, message: coreMessage(c.problem) ?? t("relay.checkFailed") });
      } else if (what === "update") {
        onStatus(await api.relayUpdate());
        setNote({ ok: true, message: t("relay.updated") });
      } else {
        await api.relayRemove();
        setConfirmRemove(false);
        onStatus(await api.relayStatus());
        toast(t("relay.removedToast"));
      }
    } catch (e) {
      if (what === "remove") setRemoveFailed(true);
      setNote({ ok: false, message: errorText(e) });
    } finally {
      setBusy(null);
    }
  };

  const forget = async () => {
    setBusy("forget");
    setNote(null);
    try {
      const f = await api.relayForget();
      setConfirmForget(false);
      onStatus(await api.relayStatus());
      if (f.removed) toast(t("relay.forgetRemoved"));
      else toast(t("relay.forgetDone", { scheduled: formatNumber(f.scheduled), review: formatNumber(f.needsReview) }));
      if (!f.removed && !f.workerDeleted) setNote({ ok: false, message: t("relay.forgetWorkerLeft") });
    } catch (e) {
      setNote({ ok: false, message: errorText(e) });
    } finally {
      setBusy(null);
    }
  };

  const changeAuto = async (on: boolean) => {
    onStatus({ ...status, auto: on });
    try {
      await api.setRelayAuto(on);
    } catch (e) {
      onStatus({ ...status, auto: !on });
      setNote({ ok: false, message: errorText(e) });
    }
  };

  const percent = Math.max(1, Math.round((status.dailyRequestsEstimate / status.freeRequestsPerDay) * 100));
  return (
    <div className="flex flex-col gap-4">
      <Toggle checked={status.auto} onChange={(on) => void changeAuto(on)} label={t("relay.auto")} description={t("relay.autoHint")} />
      <dl className="border-t border-line pt-3">
        <Row label={t("relay.version")}>
          {status.deployedVersion ?? "?"}
          {status.updateAvailable && <span className="text-muted"> {t("relay.updateAvailable", { version: status.bundledVersion })}</span>}
        </Row>
        <Row label={t("relay.lastCheckIn")}>{status.lastContact ? relativeTime(new Date(status.lastContact)) : t("relay.never")}</Row>
        <Row label={t("relay.postsHeld")}>{formatNumber(status.postsHeld)}</Row>
        <Row label={t("relay.nextRun")}>{status.nextRun ? formatDate(new Date(status.nextRun), "EEE d MMM, HH:mm") : t("relay.nothingWaiting")}</Row>
        <Row label={t("relay.usage")}>{t("relay.usageValue", { requests: formatNumber(status.dailyRequestsEstimate), free: formatNumber(status.freeRequestsPerDay), percent })}</Row>
        {!!status.replyChannels && (
          <Row label={t("relay.replies")}>
            {t("relay.repliesValue", { channels: formatNumber(status.replyChannels), checks: formatNumber(status.replyChecksPerDay ?? 0), rows: formatNumber(status.dailyRowsWrittenEstimate ?? 0), free: formatNumber(status.freeRowsWrittenPerDay ?? 100000) })}
          </Row>
        )}
        {status.accountName && <Row label={t("relay.account")}>{status.accountName}</Row>}
        <Row label={t("relay.media")}>{status.bucket ? t("relay.mediaBucket", { bucket: status.bucket }) : t("relay.mediaNone")}</Row>
      </dl>
      {status.lastProblem && <ErrorNote message={coreMessage(status.lastProblem) ?? status.lastProblem} />}
      {note && (note.ok ? <Ok message={note.message} /> : <ErrorNote message={note.message} />)}
      <div className="flex flex-wrap items-center gap-2">
        <Button onClick={() => void run("check")} busy={busy === "check"}>
          {t("relay.check")}
        </Button>
        <Button onClick={() => void run("update")} busy={busy === "update"} disabled={!status.updateAvailable}>
          {t("relay.update")}
        </Button>
      </div>
      <div className="flex flex-col gap-2 border-t border-line pt-4">
        <div className="flex items-center gap-2">
          <Button variant={confirmRemove ? "danger" : "ghost"} busy={busy === "remove"} onClick={() => (confirmRemove ? void run("remove") : setConfirmRemove(true))}>
            {confirmRemove ? t("relay.removeConfirm") : t("relay.remove")}
          </Button>
          {confirmRemove && (
            <Button variant="ghost" onClick={() => setConfirmRemove(false)}>
              {t("relay.keep")}
            </Button>
          )}
        </div>
        {confirmRemove && (
          <p className="text-[12px] text-ink" role="status">
            {t("relay.removeExplains")}
          </p>
        )}
        {removeFailed && (
          <div className="mt-2 flex flex-col gap-2">
            <p className="text-[12px] text-muted">{t("relay.forgetOffer")}</p>
            <div className="flex items-center gap-2">
              <Button variant={confirmForget ? "danger" : "ghost"} busy={busy === "forget"} onClick={() => (confirmForget ? void forget() : setConfirmForget(true))}>
                {confirmForget ? t("relay.forgetConfirm") : t("relay.forget")}
              </Button>
              {confirmForget && (
                <Button variant="ghost" onClick={() => setConfirmForget(false)}>
                  {t("relay.keep")}
                </Button>
              )}
            </div>
            {confirmForget && (
              <p className="text-[12px] text-ink" role="status">
                {t("relay.forgetExplains")}
              </p>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
