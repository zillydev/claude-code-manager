import { describe, it, expect, vi } from "vitest";
import { codeImagePath, fileLinkImagePath, inlineImagePaths, makeImageLoader, resolveImageSrc, savedImagePaths, textImagePaths } from "./imagePaths";
import type { RenderedImage, RenderedTurn } from "../types";

describe("resolveImageSrc", () => {
  it("keeps absolute and ~ paths", () => {
    expect(resolveImageSrc("/abs/a.png", null)).toBe("/abs/a.png");
    expect(resolveImageSrc("~/a.png", null)).toBe("~/a.png");
  });
  it("strips file:// and percent-decodes", () => {
    expect(resolveImageSrc("file:///tmp/a%20b.png", null)).toBe("/tmp/a b.png");
    expect(resolveImageSrc("/tmp/a%20b.png", null)).toBe("/tmp/a b.png");
  });
  it("joins relative paths to the session cwd", () => {
    expect(resolveImageSrc("shots/a.png", "/repo")).toBe("/repo/shots/a.png");
    expect(resolveImageSrc("./a.png", "/repo/")).toBe("/repo/a.png");
    expect(resolveImageSrc("shots/a.png", null)).toBeNull();
  });
  it("leaves remote, data and non-image sources alone", () => {
    expect(resolveImageSrc("https://x.com/a.png", "/repo")).toBeNull();
    expect(resolveImageSrc("http://x.com/a.png", "/repo")).toBeNull();
    expect(resolveImageSrc("data:image/png;base64,AAA", "/repo")).toBeNull();
    expect(resolveImageSrc("//cdn.x.com/a.png", "/repo")).toBeNull();
    expect(resolveImageSrc("/tmp/notes.txt", "/repo")).toBeNull();
    expect(resolveImageSrc(undefined, "/repo")).toBeNull();
  });
});

describe("codeImagePath", () => {
  it("accepts absolute and ~ image paths only", () => {
    expect(codeImagePath("/tmp/cover.jpg")).toBe("/tmp/cover.jpg");
    expect(codeImagePath(" ~/.config/x/shot.PNG ")).toBe("~/.config/x/shot.PNG");
    expect(codeImagePath("src/a.png")).toBeNull();
    expect(codeImagePath("//host/a.png")).toBeNull();
    expect(codeImagePath("/tmp/a.rs")).toBeNull();
    expect(codeImagePath("/a.png\n/b.png")).toBeNull();
  });
});

describe("fileLinkImagePath", () => {
  it("accepts file:// image links, decoding percent-escapes and stripping fragments", () => {
    expect(fileLinkImagePath("file:///tmp/shot.png")).toBe("/tmp/shot.png");
    expect(fileLinkImagePath("file:///tmp/a%20b.PNG#L1")).toBe("/tmp/a b.PNG");
    expect(fileLinkImagePath("file:///repo/README.md#L10")).toBeNull();
    expect(fileLinkImagePath("https://example.com/a.png")).toBeNull();
    expect(fileLinkImagePath("file://relative.png")).toBeNull();
    expect(fileLinkImagePath(undefined)).toBeNull();
  });
});

describe("textImagePaths", () => {
  it("extracts bare absolute and ~ image paths from prose and bullets", () => {
    expect(textImagePaths("/Users/z/shots/sessions-dark-1280x800.png")).toEqual([
      "/Users/z/shots/sessions-dark-1280x800.png",
    ]);
    expect(textImagePaths("Saved to /tmp/a.png. Also see (~/shots/b.PNG) and \"/tmp/c.webp\"!")).toEqual([
      "/tmp/a.png",
      "~/shots/b.PNG",
      "/tmp/c.webp",
    ]);
  });

  it("ignores URLs, relative paths, non-images, and extended suffixes", () => {
    expect(textImagePaths("https://example.com/a.png http://host/b.jpg //cdn.x.com/c.png")).toEqual([]);
    expect(textImagePaths("screenshots/rel.png /tmp/a.png.bak /tmp/readme.md")).toEqual([]);
  });
});

describe("inlineImagePaths", () => {
  const text = (value: string) => ({ type: "text", value });
  const el = (tagName: string, children: unknown[], properties?: Record<string, unknown>) => ({
    type: "element",
    tagName,
    ...(properties ? { properties } : {}),
    children,
  });
  it("collects inline code, file:// link, and plain-text image paths, deduped", () => {
    const p = el("p", [
      text("saved /tmp/plain.png and "),
      el("code", [text("/tmp/a.png")]),
      el("strong", [el("code", [text("/tmp/b.jpg")])]),
      el("a", [text("a.png")], { href: "file:///tmp/a.png" }),
      el("a", [text("c.png")], { href: "file:///tmp/c%20shot.png" }),
      el("a", [text("notes.md")], { href: "file:///tmp/notes.md" }),
      el("a", [text("/tmp/web-label.png")], { href: "https://example.com/d.png" }),
      el("code", [text("cargo test")]),
    ]);
    expect(inlineImagePaths(p)).toEqual(["/tmp/plain.png", "/tmp/a.png", "/tmp/b.jpg", "/tmp/c shot.png"]);
  });
  it("leaves nested blocks to their own renderer", () => {
    const li = el("li", [
      el("a", [text("a.png")], { href: "file:///tmp/a.png" }),
      el("ul", [el("li", [el("a", [text("b.png")], { href: "file:///tmp/b.png" })])]),
    ]);
    expect(inlineImagePaths(li)).toEqual(["/tmp/a.png"]);
    expect(inlineImagePaths(el("li", [el("p", [el("code", [text("/tmp/c.png")])])]))).toEqual([]);
    expect(inlineImagePaths(undefined)).toEqual([]);
  });
});

const img = (data: string): RenderedImage => ({ media_type: "image/png", data });
const toolTurn = (text: string, images?: RenderedImage[]): RenderedTurn => ({
  type: "assistant",
  timestamp: null,
  model: null,
  effort: null,
  uuid: "u",
  edit_index: 0,
  fork_index: 0,
  edit_uuid: "u",
  fork_uuid: "u",
  uuids: ["u"],
  editable: true,
  blocks: [
    { type: "text", text: "hi" },
    { type: "tool_call", id: "t", name: "screenshot", input_summary: "", input_full: {}, result: { text, is_error: false, images } },
    { type: "tool_call", id: "t2", name: "x", input_summary: "", input_full: {}, result: null },
  ],
});

describe("savedImagePaths", () => {
  it("pairs each 'Screenshot saved to' line with the image at the same index", () => {
    const m = savedImagePaths([
      toolTurn("Screenshot saved to: /var/f/s-1.png\nScreenshot saved to: /var/f/s-2.jpg\nInclude the path.", [img("A"), img("B")]),
      { type: "system", timestamp: null, content: "x" },
    ]);
    expect(m.get("/var/f/s-1.png")?.data).toBe("A");
    expect(m.get("/var/f/s-2.jpg")?.data).toBe("B");
  });
  it("maps nothing when the counts disagree", () => {
    expect(savedImagePaths([toolTurn("Screenshot saved to: /var/f/s.png", [])]).size).toBe(0);
    expect(savedImagePaths([toolTurn("Screenshot saved to: /var/f/s.png", [img("A"), img("B")])]).size).toBe(0);
  });
});

describe("makeImageLoader", () => {
  it("deduplicates concurrent reads of the same path", async () => {
    const invoke = vi.fn(async () => img("X"));
    const load = makeImageLoader(invoke);
    const [a, b] = await Promise.all([load("/a.png"), load("/a.png")]);
    expect(a).toBe(b);
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("read_image_file", { path: "/a.png" });
  });

  it("re-reads the path on a later call after the file is updated or created", async () => {
    const invoke = vi
      .fn()
      .mockRejectedValueOnce("not_found")
      .mockResolvedValueOnce(img("V1"))
      .mockResolvedValueOnce(img("V2"));
    const load = makeImageLoader(invoke);
    await expect(load("/a.png")).rejects.toBe("not_found");
    expect((await load("/a.png")).data).toBe("V1");
    expect((await load("/a.png")).data).toBe("V2");
    expect(invoke).toHaveBeenCalledTimes(3);
  });
});
