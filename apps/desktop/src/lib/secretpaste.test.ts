import { describe, expect, it } from "vitest";
import {
  detectPastedSecrets,
  maskSecret,
  normalizeSecretName,
  replaceSecretsWithPlaceholders,
} from "./secretpaste";

describe("detectPastedSecrets", () => {
  it("detects Anthropic, OpenAI, GitHub, Google, xAI, and AWS credentials", () => {
    const anthropic = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz1234";
    const openai = "sk-proj-abcdefghijklmnopqrstuvwxyz123456";
    const ghClassic = "ghp_1234567890abcdefghijklmnopqrstuvwxyz";
    const ghPat = "github_pat_11ABCDEFG0123456789_abcdefghijklmnopqrstuvwxyz";
    const google = "AIzaSyA1234567890abcdefghijklmnopqrstuv";
    const xai = "xai-abcdefghijklmnopqrstuvwxyz123456";
    const aws = "AKIAIOSFODNN7EXAMPLE";

    expect(detectPastedSecrets(anthropic)).toEqual([
      {
        start: 0,
        end: anthropic.length,
        rawValue: anthropic,
        masked: "sk-ant-…1234",
        suggestedName: "anthropic-key",
      },
    ]);

    expect(detectPastedSecrets(`Use ${openai} here`)).toEqual([
      {
        start: 4,
        end: 4 + openai.length,
        rawValue: openai,
        masked: "sk-proj-…3456",
        suggestedName: "openai-key",
      },
    ]);

    expect(detectPastedSecrets(ghClassic)[0]?.suggestedName).toBe("github-token");
    expect(detectPastedSecrets(ghPat)[0]?.suggestedName).toBe("github-token");
    expect(detectPastedSecrets(google)[0]?.suggestedName).toBe("google-api-key");
    expect(detectPastedSecrets(xai)[0]?.suggestedName).toBe("xai-key");
    expect(detectPastedSecrets(aws)[0]?.suggestedName).toBe("aws-access-key");
  });

  it("detects .env secret lines and replaces only the value", () => {
    const text = "STRIPE_SECRET_KEY=whsec_1234567890abcdef\nNODE_ENV=production";
    const matches = detectPastedSecrets(text);
    expect(matches).toHaveLength(1);
    expect(matches[0]).toMatchObject({
      rawValue: "whsec_1234567890abcdef",
      suggestedName: "stripe-secret-key",
    });
    expect(replaceSecretsWithPlaceholders(text, matches)).toBe(
      "STRIPE_SECRET_KEY=$secret(stripe-secret-key)\nNODE_ENV=production",
    );
  });

  it("disambiguates duplicate suggested names in the same paste", () => {
    const k1 = "sk-proj-aaaaaaaaaaaaaaaaaaaaaaaa1111";
    const k2 = "sk-proj-bbbbbbbbbbbbbbbbbbbbbbbb2222";
    const text = `first=${k1}\nsecond=${k2}`;
    const matches = detectPastedSecrets(text);
    expect(matches.map((m) => m.suggestedName)).toEqual(["openai-key", "openai-key-2"]);
    expect(replaceSecretsWithPlaceholders(text, matches)).toBe(
      "first=$secret(openai-key)\nsecond=$secret(openai-key-2)",
    );
  });

  it("ignores normal prose, URLs, short strings, placeholders, and non-boundary substrings", () => {
    expect(detectPastedSecrets("Hello world, please check https://example.com/api/v1/tokens")).toEqual([]);
    expect(detectPastedSecrets("const task-abcdefghijklmnopqrstuvwxyz12345 = true;")).toEqual([]);
    expect(detectPastedSecrets("API_KEY=short")).toEqual([]);
    expect(detectPastedSecrets("API_KEY=$secret(my-key)")).toEqual([]);
    expect(detectPastedSecrets("API_KEY=${ENV_VAR_NAME_LONG}")).toEqual([]);
    expect(detectPastedSecrets("sk-short")).toEqual([]);
  });
});

describe("normalizeSecretName", () => {
  it("normalizes names to Octet's [a-z0-9-] rules (1..=63, no leading dash)", () => {
    expect(normalizeSecretName("STRIPE_SECRET_KEY")).toBe("stripe-secret-key");
    expect(normalizeSecretName("---My__API  Key!!!---")).toBe("my-api-key");
    expect(normalizeSecretName("___")).toBe("secret");
    const long = "A".repeat(80);
    expect(normalizeSecretName(long)).toHaveLength(63);
    expect(normalizeSecretName(long)).toMatch(/^[a-z0-9][a-z0-9-]*$/);
  });
});

describe("maskSecret", () => {
  it("masks credentials safely without revealing the middle", () => {
    expect(maskSecret("sk-ant-api03-verysecretvalue9f2a")).toBe("sk-ant-…9f2a");
    expect(maskSecret("whsec_1234567890abcdef")).toBe("whse…cdef");
    expect(maskSecret("short")).toBe("••••");
  });
});
