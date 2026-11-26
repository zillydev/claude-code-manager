import { describe, it, expect } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { SessionHeading } from "./SessionHeading";

function spanFor(html: string, text: string): string {
  const m = html.match(new RegExp(`<span[^>]*>${text}</span>`));
  if (!m) throw new Error(`no span for ${text} in ${html}`);
  return m[0];
}

describe("SessionHeading", () => {
  it("keeps the project on one line, capped, with the full name on hover", () => {
    const span = spanFor(
      renderToStaticMarkup(<SessionHeading project="status-demo" title="t" />),
      "status-demo",
    );
    expect(span).toMatch(/class="[^"]*\bshrink-0\b/);
    expect(span).toMatch(/\btruncate\b/);
    expect(span).toMatch(/\bmax-w-\[/);
    expect(span).toContain('title="status-demo"');
  });

  it("truncates the title and lets it shrink", () => {
    const span = spanFor(renderToStaticMarkup(<SessionHeading project="p" title="A long title" />), "A long title");
    expect(span).toMatch(/\bmin-w-0\b/);
    expect(span).toMatch(/\btruncate\b/);
    expect(span).toContain('title="A long title"');
  });

  it("renders a subtitle and omits missing parts", () => {
    const html = renderToStaticMarkup(<SessionHeading title="Alias" subtitle="Raw" />);
    expect(spanFor(html, "Raw")).toMatch(/\btruncate\b/);
    expect(spanFor(html, "Raw")).toMatch(/\brelative -top-px\b/); // lifted off the shared baseline by 1px
    expect(spanFor(html, "Raw")).toMatch(/flex-\[1_1_0%\]/); // sized from the room left, so the title never gives way first
    expect(html).not.toContain("accent");
    expect(spanFor(renderToStaticMarkup(<SessionHeading project="p" />), "p")).not.toContain("min-w-0");
  });

  it("sets the project, title and subtitle on one baseline", () => {
    const html = renderToStaticMarkup(<SessionHeading project="p" title="Alias" subtitle="Raw" />);
    expect(html).toMatch(/<span class="[^"]*\bitems-baseline\b[^"]*"><span[^>]*>p<\/span><span[^>]*>Alias<\/span><span[^>]*>Raw<\/span><\/span>/);
  });
});

describe("SessionHeading provider glyph", () => {
  it("marks the project with the CLI that wrote the session, and shows none without a project", () => {
    const html = renderToStaticMarkup(<SessionHeading provider="agy" project="p" title="t" />);
    expect(html).toMatch(/data-provider="agy"[^>]*title="Antigravity CLI"/);
    expect(html.indexOf('data-provider="agy"')).toBeLessThan(html.indexOf(">p<"));
    expect(renderToStaticMarkup(<SessionHeading provider="agy" title="t" />)).not.toContain("data-provider");
  });
});
