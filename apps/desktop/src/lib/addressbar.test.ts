// The address field's rule: an address or a search (T3 Code's cases from its
// `preview.test.ts`, and Octet's own).

import { describe, expect, it } from "vitest";

import { AddressError, addressFor, isLoopbackHost, normalizeAddress, resolveAddressBarInput, WEB_ONLY } from "./addressbar";

describe("what the address field opens", () => {
  it.each([
    ["localhost:3000/?next=https://example.com", "http://localhost:3000/?next=https://example.com"],
    ["127.0.0.1:3000/#https://example.com", "http://127.0.0.1:3000/#https://example.com"],
    ["example.com/https://example.org", "https://example.com/https://example.org"],
  ])("opens the outer address when it holds another: %s", (input, expected) => {
    expect(resolveAddressBarInput(input)).toBe(expected);
  });

  it("opens what people type as addresses", () => {
    expect(resolveAddressBarInput("localhost:5173")).toBe("http://localhost:5173/");
    expect(resolveAddressBarInput("localhost:3000")).toBe("http://localhost:3000/");
    expect(resolveAddressBarInput("localhost")).toBe("http://localhost/");
    expect(resolveAddressBarInput("127.0.0.1:3000/path")).toBe("http://127.0.0.1:3000/path");
    expect(resolveAddressBarInput("my-box.tailnet.ts.net")).toBe("https://my-box.tailnet.ts.net/");
    expect(resolveAddressBarInput("cnn.com")).toBe("https://cnn.com/");
    expect(resolveAddressBarInput("devbox:8080")).toBe("https://devbox:8080/");
    expect(resolveAddressBarInput(" https://example.com/a b ")).toBe("https://example.com/a%20b");
    expect(resolveAddressBarInput("example.com:8080")).toBe("https://example.com:8080/");
    expect(resolveAddressBarInput("[::1]:3000")).toBe("http://[::1]:3000/");
    expect(resolveAddressBarInput("192.168.1.5:3000")).toBe("https://192.168.1.5:3000/");
    expect(resolveAddressBarInput("10.0.0.7")).toBe("https://10.0.0.7/");
    expect(resolveAddressBarInput("[2001:db8::1]")).toBe("https://[2001:db8::1]/");
    expect(resolveAddressBarInput("http://example.com")).toBe("http://example.com/");
    expect(resolveAddressBarInput("HTTPS://Example.com/A")).toBe("https://example.com/A");
    expect(resolveAddressBarInput("shop.localhost:5173")).toBe("http://shop.localhost:5173/");
  });

  it("searches for text that is not an address", () => {
    expect(resolveAddressBarInput("weather")).toBe("https://duckduckgo.com/?q=weather");
    expect(resolveAddressBarInput("how to center a div")).toBe("https://duckduckgo.com/?q=how%20to%20center%20a%20div");
    expect(resolveAddressBarInput("what is cnn.com")).toBe("https://duckduckgo.com/?q=what%20is%20cnn.com");
    expect(resolveAddressBarInput("what is https://example.com")).toBe(
      "https://duckduckgo.com/?q=what%20is%20https%3A%2F%2Fexample.com",
    );
    expect(resolveAddressBarInput("what is 10:30")).toBe("https://duckduckgo.com/?q=what%20is%2010%3A30");
    expect(resolveAddressBarInput("note: buy milk")).toBe("https://duckduckgo.com/?q=note%3A%20buy%20milk");
    // A bare word, and text with a dot and a space.
    expect(resolveAddressBarInput("octet")).toBe("https://duckduckgo.com/?q=octet");
    expect(resolveAddressBarInput("node.js tutorial")).toBe("https://duckduckgo.com/?q=node.js%20tutorial");
    expect(resolveAddressBarInput("a&b")).toBe("https://duckduckgo.com/?q=a%26b");
  });

  it("never puts https:// in front of a search (the old fault)", () => {
    for (const typed of ["weather tomorrow", "react hooks", "why is the sky blue"]) {
      expect(resolveAddressBarInput(typed).startsWith("https://duckduckgo.com/?q=")).toBe(true);
    }
  });

  it("refuses nothing typed and schemes that are not web pages", () => {
    expect(() => resolveAddressBarInput("  ")).toThrow(AddressError);
    expect(() => resolveAddressBarInput("ftp://example.com")).toThrow(AddressError);
    expect(() => resolveAddressBarInput("mailto:alice@example.com")).toThrow(AddressError);
    expect(() => resolveAddressBarInput("data:text/plain,hello")).toThrow(AddressError);
    expect(() => resolveAddressBarInput("javascript:alert(1)")).toThrow(AddressError);
    for (const input of ["ftp:21", "tel:5551234"]) expect(() => resolveAddressBarInput(input)).toThrow(AddressError);
    expect(resolveAddressBarInput("devbox:8080")).toBe("https://devbox:8080/");
  });

  it("searches with another template and still opens addresses directly", () => {
    const google = "https://www.google.com/search?q=%s";
    expect(resolveAddressBarInput("how to center a div", google)).toBe("https://www.google.com/search?q=how%20to%20center%20a%20div");
    expect(resolveAddressBarInput("cnn.com", google)).toBe("https://cnn.com/");
    expect(resolveAddressBarInput("a&b", "https://search.example/?q=%s&lang=en")).toBe("https://search.example/?q=a%26b&lang=en");
  });
});

describe("a whole address", () => {
  it.each([
    ["127.0.0.2:3000/path", "http://127.0.0.2:3000/path"],
    ["127.255.255.254:443/path", "http://127.255.255.254:443/path"],
    ["0x7f.0.0.2:3000", "http://127.0.0.2:3000/"],
    ["127.0.0.2.example.com:3000", "https://127.0.0.2.example.com:3000/"],
    ["https://127.0.0.2:80/path", "https://127.0.0.2:80/path"],
  ])("finds the scheme for %s", (input, expected) => {
    expect(normalizeAddress(input)).toBe(expected);
  });

  it("says why a scheme that is not a web page is not opened", () => {
    for (const [raw, protocol] of [
      ["about:blank", "about:"],
      ["mailto:alice@example.com", "mailto:"],
      ["javascript:alert(1)", "javascript:"],
    ] as const) {
      expect(() => normalizeAddress(raw)).toThrow(expect.objectContaining({ reason: "unsupported-protocol", protocol }));
    }
    expect(normalizeAddress("localhost:3000")).toBe("http://localhost:3000/");
  });

  it("knows this computer's own hosts", () => {
    expect(isLoopbackHost("localhost")).toBe(true);
    expect(isLoopbackHost("[::1]")).toBe(true);
    expect(isLoopbackHost("127.4.5.6")).toBe(true);
    expect(isLoopbackHost("localhost.")).toBe(true);
    expect(isLoopbackHost("shop.localhost")).toBe(true);
    expect(isLoopbackHost("128.0.0.1")).toBe(false);
    expect(isLoopbackHost("example.com")).toBe(false);
  });
});

describe("what the pane does with it", () => {
  it("gives the address, nothing for nothing typed, or the reason", () => {
    expect(addressFor("example.com")).toEqual({ address: "https://example.com/" });
    expect(addressFor("best pizza")).toEqual({ address: "https://duckduckgo.com/?q=best%20pizza" });
    expect(addressFor("   ")).toBeNull();
    expect(addressFor("ftp://example.com")).toEqual({ problem: WEB_ONLY });
  });
});
