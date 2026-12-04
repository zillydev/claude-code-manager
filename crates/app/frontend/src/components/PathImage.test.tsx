import { describe, it, expect } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import Markdown from "react-markdown";
import { ImagePathContext, MD_PATH_COMPONENTS, mdUrlTransform } from "./PathImage";
import type { ImageLoader } from "../lib/imagePaths";
import type { RenderedImage } from "../types";

const shot: RenderedImage = { media_type: "image/png", data: "QUJD" };

function render(md: string, saved = new Map<string, RenderedImage>(), cwd: string | null = "/repo", load: ImageLoader | null = null) {
  return renderToStaticMarkup(
    <ImagePathContext.Provider value={{ saved, cwd, load }}>
      <Markdown components={MD_PATH_COMPONENTS} urlTransform={mdUrlTransform}>
        {md}
      </Markdown>
    </ImagePathContext.Provider>,
  );
}

describe("markdown image of a local path", () => {
  it("shows a session-held screenshot as a data URL with its path", () => {
    const html = render("see ![Default view](/var/f/s-1.png) here", new Map([["/var/f/s-1.png", shot]]));
    expect(html).toContain('src="data:image/png;base64,QUJD"');
    expect(html).toContain("/var/f/s-1.png");
    expect(html).toContain("Default view");
  });

  it("wraps in a span so the paragraph holds no div", () => {
    const html = render("text ![a](/x.png) more", new Map([["/x.png", shot]]));
    expect(html).toMatch(/^<p>text <span/);
    expect(html.slice(0, html.indexOf("</p>"))).not.toContain("<div");
  });

  it("never emits a bare <img src=path> for a local file", () => {
    const html = render("![a](/tmp/gone.png)");
    expect(html).not.toContain('src="/tmp/gone.png"');
    expect(html).not.toContain("<img");
    expect(html).toContain("/tmp/gone.png");
    expect(html).toContain('data-label="image not found ·"');
  });

  it("keeps the same text while loading and once missing, so find offsets hold", () => {
    const text = (html: string) => html.replace(/<[^>]*>/g, "");
    const md = "![shot](/tmp/gone.png) then term";
    const loading = render(md, undefined, "/repo", () => new Promise(() => {}));
    const missing = render(md);
    expect(missing).toContain("image not found");
    expect(text(loading)).toBe(text(missing));
  });

  it("reads a file:// image source as its path", () => {
    expect(render("![a](file:///var/f/s-1.png)", new Map([["/var/f/s-1.png", shot]]))).toContain("data:image/png;base64,QUJD");
  });

  it("shows a file:// link as its path from the cwd and its lines, with no link to follow", () => {
    const html = render("see [SKILL.md](file:///repo/skills/a/SKILL.md#L67-L88) and [x](file:///etc/passwd)");
    expect(html).toContain("skills/a/SKILL.md:67-88");
    expect(html).toContain("/etc/passwd");
    expect(html).not.toContain("<a");
  });

  it("keeps remote images as plain img", () => {
    expect(render("![a](https://x.com/a.png)")).toContain('src="https://x.com/a.png"');
  });
});

describe("backticked image paths", () => {
  it("puts a thumbnail under the paragraph when the session holds the image", () => {
    const html = render("Saved to `/var/f/s-1.png` ok", new Map([["/var/f/s-1.png", shot]]));
    expect(html).toContain("<code>/var/f/s-1.png</code>");
    expect(html).toMatch(/<\/p><span[^>]*><img[^>]*src="data:image\/png;base64,QUJD"/);
  });

  it("adds nothing for a path it cannot resolve", () => {
    expect(render("The logo is `/logo.png`.")).toBe("<p>The logo is <code>/logo.png</code>.</p>");
  });

  it("works in tight list items", () => {
    const html = render("- shot: `/var/f/s-1.png`", new Map([["/var/f/s-1.png", shot]]));
    expect(html).toMatch(/<li>shot: <code>\/var\/f\/s-1.png<\/code><span[^>]*><img/);
  });
});

describe("file:// image links", () => {
  it("renders the link label and a thumbnail under a tight list item when the image resolves", () => {
    const html = render("- Normal width: [shot.png](file:///repo/screenshots/shot.png)", new Map([["/repo/screenshots/shot.png", shot]]));
    expect(html).toContain("screenshots/shot.png");
    expect(html).not.toContain("<a");
    expect(html).toMatch(/<li>Normal width: <span[^>]*>screenshots\/shot\.png<\/span><span[^>]*><img[^>]*src="data:image\/png;base64,QUJD"/);
  });

  it("renders a thumbnail under a paragraph and skips missing or non-image file:// links", () => {
    const ok = render("See [shot.png](file:///var/f/s-1.png).", new Map([["/var/f/s-1.png", shot]]));
    expect(ok).toMatch(/<\/p><span[^>]*><img[^>]*src="data:image\/png;base64,QUJD"/);

    const missing = render("See [gone.png](file:///var/f/gone.png) and [doc.md](file:///repo/doc.md).");
    expect(missing).not.toContain("<img");
    expect(missing).toContain("/var/f/gone.png");
    expect(missing).toContain("doc.md");
  });
});

describe("bare plain-text image paths", () => {
  it("renders a thumbnail under a bullet or paragraph when the file resolves", () => {
    const bullet = render("- /repo/screenshots/shot.png", new Map([["/repo/screenshots/shot.png", shot]]));
    expect(bullet).toMatch(/<li>\/repo\/screenshots\/shot\.png<span[^>]*><img[^>]*src="data:image\/png;base64,QUJD"/);

    const para = render("Saved to /var/f/s-1.png.", new Map([["/var/f/s-1.png", shot]]));
    expect(para).toMatch(/<\/p><span[^>]*><img[^>]*src="data:image\/png;base64,QUJD"/);
  });

  it("ignores missing bare paths and web URLs", () => {
    expect(render("- /tmp/gone.png\n- https://example.com/a.png")).not.toContain("<img");
  });
});
