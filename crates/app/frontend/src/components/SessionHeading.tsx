import type { Provider } from "../types";
import ProviderIcon from "./ProviderIcon";

/** Left side of a session header row: the CLI's glyph, project, title, optional subtitle. The subtitle gives way first. */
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
    // Sized from the room the buttons leave, down to 16rem (the project and a few words of title); under that the row
    // wraps the buttons below, and the heading takes the whole row.
    <span className="flex min-w-[min(100%,16rem)] flex-[1_1_0%] items-center gap-3 overflow-hidden">
      {/* The header rows space their parts 12px apart; the glyph sits half that from the project it marks. */}
      {project && provider && <ProviderIcon provider={provider} className="-mr-1.5 text-[var(--color-accent)]" />}
      {/* The smaller subtitle shares the title's baseline, which the row's centring would lift it off; a 1px lift
          keeps it from reading as sunk, as smaller text on a shared baseline does. */}
      <span className="flex min-w-0 flex-1 items-baseline gap-3">
        {project && (
          <span
            className="shrink-0 max-w-[min(16rem,50%)] truncate font-medium text-[var(--color-accent)]"
            title={project}
          >
            {project}
          </span>
        )}
        {/* dir="auto" cuts right-to-left text at its end, not its start. The subtitle stretches over the room
            left, so text-left keeps a short right-to-left one beside the title. */}
        {title && (
          <span dir="auto" className="min-w-0 truncate font-medium text-[var(--color-text)]" title={title}>
            {title}
          </span>
        )}
        {subtitle && (
          <span
            dir="auto"
            data-yields
            className="relative -top-px min-w-0 flex-[1_1_0%] truncate text-left text-xs text-[var(--color-text-dim)]"
            title={subtitle}
          >
            {subtitle}
          </span>
        )}
      </span>
    </span>
  );
}
