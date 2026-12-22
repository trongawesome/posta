import { createContext, useCallback, useContext, useEffect, useId, useLayoutEffect, useRef, useState, type ButtonHTMLAttributes, type ReactNode } from "react";
import { Cancel01Icon, Loading03Icon, Tick02Icon, Video01Icon, ViewIcon, ViewOffSlashIcon } from "./icons";
import type { Channel, PostStatus } from "../lib/types";
import { PlatformMark } from "../lib/platforms";
import { isTestArea } from "../lib/pinterest";
import { mediaUrl } from "../lib/api";
import { t } from "../i18n";

// ---------------------------------------------------------------- buttons

type Variant = "primary" | "secondary" | "ghost" | "danger";

const variants: Record<Variant, string> = {
  // After Pond: a blue pill for the one main action, a white pill with a hairline edge for the rest.
  primary: "bg-accent text-on-accent shadow-accent hover:bg-accent-hover disabled:bg-ink-disabled disabled:shadow-none",
  secondary: "bg-transparent text-ink shadow-control hover:bg-hover disabled:text-faint",
  ghost: "text-ink hover:bg-hover disabled:text-faint",
  danger: "bg-danger text-on-accent shadow-accent hover:brightness-95 disabled:opacity-50",
};

export function Button({
  variant = "secondary",
  size = "md",
  busy,
  className = "",
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: Variant; size?: "sm" | "md"; busy?: boolean }) {
  const sizing = size === "sm" ? "h-7 px-3 text-[12px]" : "h-8 px-3.5 text-[13px]";
  return (
    <button
      type="button"
      {...rest}
      disabled={rest.disabled || busy}
      className={`inline-flex items-center justify-center gap-1.5 rounded-full font-medium whitespace-nowrap transition-[background-color,filter,color] duration-150 ${sizing} ${variants[variant]} ${className}`}
    >
      {busy && <Loading03Icon size={14} className="animate-spin" aria-hidden />}
      {children}
    </button>
  );
}

export function IconButton({ label, children, className = "", ...rest }: ButtonHTMLAttributes<HTMLButtonElement> & { label: string }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      {...rest}
      className={`inline-flex h-7 w-7 items-center justify-center rounded-btn text-muted transition-colors hover:bg-hover hover:text-ink disabled:opacity-40 ${className}`}
    >
      {children}
    </button>
  );
}

// ---------------------------------------------------------------- status

/** A post status in words ("Scheduled"). */
export const statusLabel = (status: PostStatus): string => t(`status.${status}`);

const STATUS_COLOR: Record<PostStatus, string> = {
  draft: "bg-st-draft",
  scheduled: "bg-st-scheduled",
  publishing: "bg-st-publishing",
  published: "bg-st-published",
  failed: "bg-st-failed",
  needs_review: "bg-st-review",
};

export function StatusDot({ status, className = "" }: { status: PostStatus; className?: string }) {
  return <span className={`inline-block h-[7px] w-[7px] shrink-0 rounded-full ${STATUS_COLOR[status]} ${className}`} aria-hidden />;
}

// ---------------------------------------------------------------- avatar

const AVATAR_TINTS = ["#F1E6DA", "#E2ECF5", "#E6F0E1", "#EFE6F3", "#F5EFD9", "#E4EEEE"];

export function Avatar({ channel, size = 24, badge = true }: { channel: Pick<Channel, "name" | "provider" | "avatarUrl" | "id">; size?: number; badge?: boolean }) {
  const initials = channel.name
    .split(/\s+/)
    .map((s) => s[0])
    .join("")
    .slice(0, 2)
    .toUpperCase();
  const tint = AVATAR_TINTS[[...channel.id].reduce((a, c) => a + c.charCodeAt(0), 0) % AVATAR_TINTS.length];
  const badgeSize = Math.max(10, Math.round(size * 0.5));
  // Platforms' picture links expire (Facebook, Instagram, Threads, TikTok sign theirs);
  // one that no longer loads shows the initials, never the browser's broken-image mark.
  const [broken, setBroken] = useState<string | null>(null);
  const picture = channel.avatarUrl && channel.avatarUrl !== broken ? channel.avatarUrl : null;
  return (
    <span className="relative inline-flex shrink-0" style={{ width: size, height: size }}>
      {picture ? (
        <img src={picture} alt="" onError={() => setBroken(picture)} className="h-full w-full rounded-full object-cover" />
      ) : (
        <span
          className="flex h-full w-full items-center justify-center rounded-full font-medium text-[#3d3d3b]"
          style={{ background: tint, fontSize: size * (badge ? 0.34 : 0.38), paddingInlineEnd: badge ? size * 0.14 : 0, paddingBottom: badge ? size * 0.1 : 0 }}
          aria-hidden
        >
          {initials}
        </span>
      )}
      {badge && (
        <span className="absolute -end-[3px] -bottom-[3px] rounded-full bg-surface p-px shadow-[0_0_0_1px_rgba(0,0,0,0.06)]" style={{ lineHeight: 0 }}>
          <PlatformMark provider={channel.provider} size={badgeSize} />
        </span>
      )}
    </span>
  );
}

/** Says that a channel posts to Pinterest's test area; nothing for any other channel. */
export function TestAreaTag({ provider, className = "" }: { provider: string | undefined; className?: string }) {
  if (!isTestArea(provider)) return null;
  return (
    <span title={t("testArea.note")} className={`inline-flex shrink-0 items-center rounded-full border border-line-strong px-1.5 text-[11px] leading-[16px] whitespace-nowrap text-muted ${className}`}>
      {t("testArea.label")}
    </span>
  );
}

// ---------------------------------------------------------------- modal

/**
 * Popovers inside a modal (emoji picker, link field, mention list) register
 * here while open, so Esc closes them first and leaves the modal open.
 */
export const escapeLayer = {
  count: 0,
  open() {
    this.count += 1;
  },
  close() {
    this.count = Math.max(0, this.count - 1);
  },
};

/** Open dialogs, oldest first. */
const openModals: object[] = [];

export function Modal({
  label,
  onClose,
  children,
  className = "",
}: {
  label: string;
  onClose: () => void;
  children: ReactNode;
  className?: string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const closeRef = useRef(onClose);
  closeRef.current = onClose;

  useEffect(() => {
    const prev = document.activeElement as HTMLElement | null;
    const node = ref.current;
    // A dialog opened over another (post statistics over the composer):
    // only the top one answers Escape and keeps Tab inside.
    const layer = {};
    openModals.push(layer);
    // Focus the first field, or the dialog itself.
    const first = node?.querySelector<HTMLElement>("[data-autofocus]") ?? node;
    first?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (openModals[openModals.length - 1] !== layer) return;
      if (e.key === "Escape") {
        if (escapeLayer.count > 0 || e.defaultPrevented) return;
        e.stopPropagation();
        closeRef.current();
      }
      if (e.key === "Tab" && node) {
        const items = [...node.querySelectorAll<HTMLElement>('button, [href], input, select, textarea, [contenteditable="true"], [tabindex]:not([tabindex="-1"])')].filter(
          (el) => !el.hasAttribute("disabled") && el.offsetParent !== null,
        );
        if (!items.length) return;
        const firstEl = items[0];
        const lastEl = items[items.length - 1];
        if (e.shiftKey && document.activeElement === firstEl) {
          e.preventDefault();
          lastEl.focus();
        } else if (!e.shiftKey && document.activeElement === lastEl) {
          e.preventDefault();
          firstEl.focus();
        }
      }
    };
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      openModals.splice(openModals.indexOf(layer), 1);
      prev?.focus?.();
    };
  }, []);

  return (
    <div
      className="anim-fade fixed inset-0 z-40 flex items-center justify-center bg-scrim p-12"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        ref={ref}
        role="dialog"
        aria-modal="true"
        aria-label={label}
        tabIndex={-1}
        className={`anim-pop flex max-h-full flex-col overflow-hidden rounded-dialog bg-elevated shadow-dialog outline-none ${className}`}
      >
        {children}
      </div>
    </div>
  );
}

export function ModalHeader({ title, onClose, children }: { title: string; onClose: () => void; children?: ReactNode }) {
  return (
    <div className="flex h-12 shrink-0 items-center gap-3 border-b border-line px-4">
      <h2 className="text-[14px] font-medium">{title}</h2>
      <div className="flex flex-1 items-center gap-2">{children}</div>
      <IconButton label={t("common.close")} onClick={onClose}>
        <Cancel01Icon size={16} />
      </IconButton>
    </div>
  );
}

// ---------------------------------------------------------------- fields

export function TextField({
  label,
  value,
  onChange,
  kind = "text",
  hint,
  placeholder,
  autoFocus,
  invalid,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  kind?: "text" | "password";
  hint?: ReactNode;
  placeholder?: string;
  autoFocus?: boolean;
  invalid?: boolean;
}) {
  const id = useId();
  const [shown, setShown] = useState(false);
  const masked = kind === "password" && !shown;
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-[13px] font-medium">
        {label}
      </label>
      <div
        className={`flex h-9 items-center rounded-item border bg-field pe-1 transition-[border-color,box-shadow] duration-150 focus-within:border-accent focus-within:shadow-[0_0_0_3px_var(--color-accent-tint)] ${invalid ? "border-st-failed" : "border-line-strong"}`}
      >
        <input
          id={id}
          type={masked ? "password" : "text"}
          value={value}
          onChange={(e) => onChange(e.target.value)}
          placeholder={placeholder}
          spellCheck={false}
          autoComplete="off"
          data-autofocus={autoFocus ? "" : undefined}
          aria-invalid={invalid || undefined}
          className={`h-full min-w-0 flex-1 bg-transparent px-3 outline-none placeholder:text-faint ${kind === "password" ? "font-mono text-[12px]" : ""}`}
        />
        {kind === "password" && (
          <IconButton label={shown ? t("ui.hideField", { field: label }) : t("ui.showField", { field: label })} onClick={() => setShown((s) => !s)}>
            {shown ? <ViewOffSlashIcon size={15} /> : <ViewIcon size={15} />}
          </IconButton>
        )}
      </div>
      {hint && <p className="text-[12px] text-muted">{hint}</p>}
    </div>
  );
}

export function Toggle({
  checked,
  onChange,
  label,
  description,
  disabled,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label: string;
  description?: string;
  disabled?: boolean;
}) {
  const id = useId();
  return (
    <div className="flex items-start justify-between gap-6">
      <div>
        <label htmlFor={id} className="font-medium">
          {label}
        </label>
        {description && <p className="mt-0.5 text-muted">{description}</p>}
      </div>
      <button
        id={id}
        type="button"
        role="switch"
        aria-checked={checked}
        disabled={disabled}
        onClick={() => onChange(!checked)}
        className={`relative mt-0.5 h-5 w-9 shrink-0 rounded-full transition-colors disabled:opacity-50 ${checked ? "bg-switch-on" : "bg-track"}`}
      >
        <span className={`absolute top-0.5 start-0.5 h-4 w-4 rounded-full bg-white shadow-sm transition-transform duration-200 ease-[var(--ease-snap)] ${checked ? "translate-x-4 rtl:-translate-x-4" : ""}`} />
      </button>
    </div>
  );
}

// ---------------------------------------------------------------- states

export function Spinner({ label = t("common.loading") }: { label?: string }) {
  return (
    <div className="flex items-center gap-2 text-muted" role="status">
      <Loading03Icon size={14} className="animate-spin" aria-hidden />
      <span>{label}…</span>
    </div>
  );
}

export function EmptyState({ title, body, action, icon }: { title: string; body?: ReactNode; action?: ReactNode; icon?: ReactNode }) {
  return (
    <div className="flex flex-col items-center justify-center gap-2 px-6 py-16 text-center">
      {icon && <div className="mb-2 text-faint">{icon}</div>}
      <p className="font-medium">{title}</p>
      {body && <p className="max-w-sm text-muted">{body}</p>}
      {action && <div className="mt-3">{action}</div>}
    </div>
  );
}

export function ErrorNote({ message, onRetry }: { message: string; onRetry?: () => void }) {
  return (
    <div role="alert" className="flex items-start gap-3 rounded-btn border border-danger-line bg-danger-bg px-3 py-2.5">
      <span className="mt-[5px] h-[7px] w-[7px] shrink-0 rounded-full bg-st-failed" aria-hidden />
      <p className="min-w-0 flex-1 break-words text-danger-ink">{message}</p>
      {onRetry && (
        <Button size="sm" variant="ghost" onClick={onRetry}>
          {t("common.tryAgain")}
        </Button>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- toasts

/** A button in a toast, such as Undo. The toast stays longer and closes when it is clicked. */
export interface ToastAction {
  label: string;
  onClick: () => void;
}
interface Toast {
  id: number;
  text: string;
  action?: ToastAction;
}
const ToastCtx = createContext<(text: string, action?: ToastAction) => void>(() => {});

export function ToastProvider({ children }: { children: ReactNode }) {
  const [toasts, setToasts] = useState<Toast[]>([]);
  const push = useCallback((text: string, action?: ToastAction) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t, { id, text, action }]);
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), action ? 8000 : 3200);
  }, []);
  return (
    <ToastCtx.Provider value={push}>
      {children}
      <div className="pointer-events-none fixed end-5 bottom-5 z-50 flex flex-col items-end gap-2" aria-live="polite">
        {toasts.map((t) => (
          <div
            key={t.id}
            className="anim-pop flex items-center gap-2 rounded-btn bg-ink px-3 py-2 text-on-ink shadow-menu"
          >
            <Tick02Icon size={14} className="toast-check" aria-hidden />
            {t.text}
            {t.action && (
              <button
                type="button"
                onClick={() => {
                  setToasts((all) => all.filter((x) => x.id !== t.id));
                  t.action!.onClick();
                }}
                className="pointer-events-auto -my-1 ms-1 rounded-inner px-2 py-1 font-medium text-on-ink underline-offset-2 hover:bg-on-ink/15 hover:underline focus-visible:outline focus-visible:outline-2 focus-visible:outline-white"
              >
                {t.action.label}
              </button>
            )}
          </div>
        ))}
      </div>
    </ToastCtx.Provider>
  );
}

export const useToast = () => useContext(ToastCtx);

// ---------------------------------------------------------------- media

/**
 * A thumbnail for a photo or a video. Videos use a <video> element showing
 * their first frame; if the file can't be played, a quiet tile says "Video".
 */
export function MediaThumb({
  media,
  className = "",
  controls = false,
  alt = "",
}: {
  media: { path: string; mime: string };
  className?: string;
  controls?: boolean;
  alt?: string;
}) {
  const [broken, setBroken] = useState(false);
  const isVideo = media.mime.startsWith("video/");
  if (isVideo && broken) {
    return (
      <span className={`flex flex-col items-center justify-center gap-1 bg-[#2b2b2b] text-[11px] text-white/80 ${className}`} role="img" aria-label={alt || t("media.video")}>
        <Video01Icon size={16} aria-hidden />
        {t("media.video")}
      </span>
    );
  }
  if (isVideo) {
    // "#t=0.1" asks for an early frame so the poster isn't black.
    const src = mediaUrl(media);
    return (
      <video
        src={src.startsWith("data:") ? src : `${src}#t=0.1`}
        className={`bg-[#2b2b2b] ${className}`}
        muted
        playsInline
        preload="metadata"
        controls={controls}
        aria-label={alt || t("media.video")}
        onError={() => setBroken(true)}
      />
    );
  }
  return <img src={mediaUrl(media)} alt={alt} className={className} />;
}

// ---------------------------------------------------------------- misc

export function Segmented<T extends string>({
  value,
  onChange,
  options,
  label,
}: {
  value: T;
  onChange: (v: T) => void;
  options: { value: T; label: string }[];
  label: string;
}) {
  // One pill slides to the chosen option. It is placed before paint, and only
  // slides once it has been placed, so it never flies in on first show.
  const group = useRef<HTMLDivElement>(null);
  const [pill, setPill] = useState<{ x: number; w: number; ready: boolean } | null>(null);
  useLayoutEffect(() => {
    const place = () => {
      const el = group.current?.querySelector<HTMLElement>('[aria-checked="true"]');
      if (!el) return setPill(null);
      setPill((p) => ({ x: el.offsetLeft, w: el.offsetWidth, ready: !!p }));
    };
    place();
    // Labels change width with the language and the font loading.
    const ro = new ResizeObserver(place);
    if (group.current) ro.observe(group.current);
    return () => ro.disconnect();
  }, [value, options.length]);
  return (
    <div ref={group} role="radiogroup" aria-label={label} className="relative inline-flex h-8 shrink-0 items-center rounded-full bg-hover p-0.5">
      {pill && (
        <span
          aria-hidden
          className={`absolute top-0.5 bottom-0.5 left-0 rounded-full bg-elevated shadow-control motion-reduce:transition-none ${pill.ready ? "transition-[transform,width] duration-200 ease-snap" : ""}`}
          style={{ width: pill.w, transform: `translateX(${pill.x}px)` }}
        />
      )}
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          role="radio"
          aria-checked={value === o.value}
          onClick={() => onChange(o.value)}
          className={`relative h-full whitespace-nowrap rounded-full px-3 text-[12px] font-medium transition-colors duration-200 ${value === o.value ? `text-ink ${pill ? "" : "bg-elevated shadow-control"}` : "text-muted hover:text-ink"}`}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

/** `count`: how many of the page's things there are, after the title. */
export function PageHeader({ title, count, description, children }: { title: string; count?: number; description?: ReactNode; children?: ReactNode }) {
  return (
    <header className="flex min-h-12 shrink-0 items-center gap-4 border-b border-line px-page">
      <div className="flex-1 py-2.5">
        <h1 className="text-[14px] font-medium">
          {title}
          {count !== undefined && <span className="ms-1.5 font-normal text-faint tabular-nums">{count}</span>}
        </h1>
        {description && <p className="text-muted">{description}</p>}
      </div>
      {children}
    </header>
  );
}
