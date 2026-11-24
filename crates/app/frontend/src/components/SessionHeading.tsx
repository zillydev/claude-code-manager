import type { Provider } from "../types";
import ProviderIcon from "./ProviderIcon";

/** Left side of a session header row: the CLI's glyph, project, title, optional raw-title subtitle. The title gives way first. */
export function SessionHeading({
  provider,
  project,
  title,
  subtitle,
}: {
  provider?: Provider;
  project?: string;
  title?: string;
  subtitle?: string;
}) {
  return (
    <>
      {/* The header rows space their parts 12px apart; the glyph sits half that from the project it marks. */}
      {project && provider && <ProviderIcon provider={provider} className="-mr-1.5 text-[var(--color-accent)]" />}
      {project && (
        <span
          className="shrink-0 max-w-[16rem] truncate font-medium text-[var(--color-accent)]"
          title={project}
        >
          {project}
        </span>
      )}
      {title && (
        <span className="min-w-0 truncate font-medium text-[var(--color-text)]" title={title}>
          {title}
        </span>
      )}
      {subtitle && (
        <span className="min-w-0 truncate text-xs text-[var(--color-text-dim)]" title={subtitle}>
          {subtitle}
        </span>
      )}
    </>
  );
}
