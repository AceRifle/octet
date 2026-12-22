import { describe, expect, it } from "vitest";

import { displayForwardedUrl, forwardedUrl, parseLoopbackPort } from "./portforward";

describe("portforward", () => {
  it("extracts port and path from localhost and 127.0.0.1 HTTP URLs", () => {
    expect(parseLoopbackPort("http://localhost:5173")).toEqual({ port: 5173, path: "/" });
    expect(parseLoopbackPort("http://localhost:5173/")).toEqual({ port: 5173, path: "/" });
    expect(parseLoopbackPort("http://localhost:3000/dashboard?tab=1#top")).toEqual({
      port: 3000,
      path: "/dashboard?tab=1#top",
    });
    expect(parseLoopbackPort("http://127.0.0.1:8080/api/health")).toEqual({
      port: 8080,
      path: "/api/health",
    });
    expect(parseLoopbackPort("http://[::1]:4321/docs")).toEqual({
      port: 4321,
      path: "/docs",
    });
  });

  it("ignores non-loopback URLs, non-http schemes, and invalid/missing ports", () => {
    expect(parseLoopbackPort("https://example.com:5173/")).toBeNull();
    expect(parseLoopbackPort("http://192.168.1.10:5173/")).toBeNull();
    expect(parseLoopbackPort("http://localhost/")).toBeNull();
    expect(parseLoopbackPort("http://localhost:0/")).toBeNull();
    expect(parseLoopbackPort("https://localhost:5173/")).toBeNull();
    expect(parseLoopbackPort("about:blank")).toBeNull();
    expect(parseLoopbackPort("not a url")).toBeNull();
  });

  it("builds local loopback forwarded URLs", () => {
    expect(forwardedUrl(54321, "/")).toBe("http://127.0.0.1:54321/");
    expect(forwardedUrl(54321, "/app?x=1#s")).toBe("http://127.0.0.1:54321/app?x=1#s");
    expect(forwardedUrl(54321, "app")).toBe("http://127.0.0.1:54321/app");
  });

  it("formats friendly display URLs for forwarded remote servers", () => {
    expect(displayForwardedUrl(5173, "Server", "/")).toBe("http://localhost:5173/ (on Server)");
    expect(displayForwardedUrl(3000, "Work Mac", "/settings?a=1")).toBe(
      "http://localhost:3000/settings?a=1 (on Work Mac)",
    );
  });
});
