import { getRuntimeNetworkSettings } from "@/shared/state/network-runtime";
import { invoke } from "@tauri-apps/api/core";
import { getRuntimeAnkiSettings } from "@/shared/state/anki-runtime";
import type { DictionaryEntry } from "@/shared/types/dictionary";
import type { AnkiSettings } from "@/shared/types/settings";
import {
  collectPronunciations,
  splitMeaningsByPriority,
} from "@/shared/lib/dictionary-entry";

const ANKICONNECT_VERSION = 6;
/**
 * The app's own note type, created on demand. Anki names its stock note types
 * and their fields in the interface language ("问答题" with 正面/背面 in
 * Chinese), so no built-in name can be relied on to exist.
 */
const APP_NOTE_TYPE = "AIctionary";
/**
 * The stock note type of an English Anki. Cards were always saved to it before
 * the app had its own, and Anki looks for duplicates within one note type, so
 * it stays in use wherever it exists.
 */
const STOCK_NOTE_TYPE = "Basic";
const FRONT_FIELD = "Front";
const BACK_FIELD = "Back";

export type AnkiErrorCode =
  | "unreachable"
  | "collection_unavailable"
  | "duplicate"
  | "note_type_incompatible";

/** An Anki failure the user can act on; the UI translates its code. */
export class AnkiError extends Error {
  readonly code: AnkiErrorCode;

  constructor(code: AnkiErrorCode, message: string) {
    super(message);
    this.name = "AnkiError";
    this.code = code;
  }
}

type AnkiCardTheme = AnkiSettings["cardTheme"];

type AddEntryOptions = {
  signal?: AbortSignal;
  settingsOverride?: Partial<AnkiSettings>;
};

type AnkiConnectResponse<T> = {
  result: T;
  error: string | null;
};

type AnkiRequestPayload<Params> = {
  action: string;
  version: number;
  params?: Params;
};

function escapeHtml(value: string) {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function formatMultiline(value: string) {
  return escapeHtml(value).replace(/\n/g, "<br />");
}

function resolveCardTheme(theme?: AnkiCardTheme): AnkiCardTheme {
  return theme === "dark" ? "dark" : "light";
}

function buildCardStyles() {
  return `
  <style>
    .aic-theme {
      font-family: 'Inter', 'SF Pro Display', -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif;
    }

    .aic-theme,
    .aic-theme[data-theme="light"] {
      --aic-surface: #ffffff;
      --aic-panel: #f8fafc;
      --aic-panel-strong: #eef2ff;
      --aic-border: #e2e8f0;
      --aic-text: #0f172a;
      --aic-muted: #6b7280;
      --aic-badge-bg: #e3e9ff;
      --aic-badge-text: #1d4ed8;
      --aic-example: #1d4ed8;
    }

    .aic-theme[data-theme="dark"] {
      --aic-surface: #0f172a;
      --aic-panel: #111b2a;
      --aic-panel-strong: rgba(59, 130, 246, 0.12);
      --aic-border: rgba(148, 163, 184, 0.35);
      --aic-text: #eef1f7;
      --aic-muted: #94a3b8;
      --aic-badge-bg: rgba(59, 130, 246, 0.2);
      --aic-badge-text: #93c5fd;
      --aic-example: #60a5fa;
    }

    .aic-card {
      background: var(--aic-surface);
      color: var(--aic-text);
      border-radius: 16px;
      border: 1px solid var(--aic-border);
      padding: 20px 22px;
      line-height: 1.55;
    }

    .aic-word {
      font-size: 2.1rem;
      font-weight: 600;
      letter-spacing: -0.02em;
    }

    .aic-word--small {
      font-size: 1.6rem;
    }

    .aic-pron {
      margin-top: 6px;
      font-size: 0.9rem;
      color: var(--aic-muted);
    }

    .aic-definition {
      margin-top: 10px;
      font-size: 1rem;
    }

    .aic-section {
      margin-top: 18px;
      display: flex;
      flex-direction: column;
      gap: 10px;
    }

    .aic-section-title {
      font-size: 0.72rem;
      text-transform: uppercase;
      letter-spacing: 0.15em;
      color: var(--aic-muted);
    }

    .aic-badges {
      display: flex;
      flex-wrap: wrap;
      gap: 6px;
    }

    .aic-badge {
      padding: 2px 10px;
      border-radius: 999px;
      background: var(--aic-badge-bg);
      color: var(--aic-badge-text);
      font-size: 0.78rem;
      font-weight: 500;
    }

    .aic-stack {
      display: flex;
      flex-direction: column;
      gap: 10px;
    }

    .aic-definition-card,
    .aic-comparison-card {
      border: 1px solid var(--aic-border);
      border-radius: 12px;
      padding: 12px 14px;
      background: var(--aic-panel);
    }

    .aic-comparison-card {
      background: var(--aic-panel-strong);
      font-size: 0.92rem;
    }

    .aic-muted {
      color: var(--aic-muted);
      font-size: 0.92rem;
    }

    .aic-definition-card strong,
    .aic-comparison-card strong {
      display: block;
      font-size: 0.78rem;
      text-transform: uppercase;
      letter-spacing: 0.18em;
      color: var(--aic-muted);
      margin-bottom: 6px;
    }

    .aic-gloss {
      font-weight: 600;
    }

    .aic-example {
      margin-top: 6px;
      font-size: 0.82rem;
      color: var(--aic-example);
    }

    .aic-footer {
      margin-top: 22px;
      font-size: 0.78rem;
      color: var(--aic-muted);
      text-align: center;
    }
  </style>
  `.trim();
}

function formatPronunciations(entry: DictionaryEntry): string {
  const pronunciations = collectPronunciations(entry);
  if (!pronunciations.length) {
    return "";
  }

  return pronunciations
    .map((pronunciation) => {
      const rendered = pronunciation.ipa ?? pronunciation.text ?? "";
      const tags = pronunciation.tags.join(" ");
      return escapeHtml(tags ? `${tags} ${rendered}` : rendered);
    })
    .join(" · ");
}

function buildFrontContent(entry: DictionaryEntry, theme: AnkiCardTheme) {
  const styles = buildCardStyles();
  const themeAttr = resolveCardTheme(theme);
  const word = escapeHtml(entry.headword ?? "");
  const pronunciation = formatPronunciations(entry);

  return `
  ${styles}
  <div class="aic-theme" data-theme="${themeAttr}">
    <div class="aic-card">
      <div class="aic-word">${word}</div>
      ${pronunciation ? `<div class="aic-pron">${pronunciation}</div>` : ""}
    </div>
  </div>
  `.trim();
}

function buildFormsSection(entry: DictionaryEntry) {
  const badges = entry.pos_groups
    .flatMap((group) => group.forms)
    .filter((form) => form.text.trim())
    .map(
      (form) => `
        <span class="aic-badge">${escapeHtml(
          form.tags.length ? `${form.tags.join(" ")} · ${form.text}` : form.text
        )}</span>
      `
    );

  if (!badges.length) {
    return "";
  }

  return `
    <div class="aic-section">
      <div class="aic-section-title">Word forms</div>
      <div class="aic-badges">${badges.join("\n")}</div>
    </div>
  `;
}

function buildMeaningsSection(entry: DictionaryEntry) {
  const cards = entry.pos_groups.map((group) => {
    // Cards stay compact: rare meanings are dropped unless the group has
    // nothing else (the distribution contract's fallback rule).
    const { visible } = splitMeaningsByPriority(group);

    const meanings = visible
      .map((meaning) => {
        const segments: string[] = [];
        const gloss = meaning.short_gloss?.trim();
        if (gloss) {
          segments.push(`<div class="aic-gloss">${escapeHtml(gloss)}</div>`);
        }
        segments.push(`<div>${formatMultiline(meaning.learner_explanation)}</div>`);

        const examples = meaning.examples
          .slice(0, 1)
          .flatMap((example) => [
            `<div class="aic-example">EN · ${formatMultiline(example.text)}</div>`,
            `<div class="aic-example">CN · ${formatMultiline(example.translation)}</div>`,
          ]);

        return `${segments.join("\n")}${examples.join("\n")}`;
      })
      .join('<div style="height: 8px"></div>');

    return `
      <div class="aic-definition-card">
        <strong>${escapeHtml(group.pos)}</strong>
        <div class="aic-muted">${formatMultiline(group.summary)}</div>
        <div style="height: 6px"></div>
        ${meanings}
      </div>
    `;
  });

  if (!cards.length) {
    return "";
  }

  return `
    <div class="aic-section">
      <div class="aic-section-title">Meanings</div>
      <div class="aic-stack">
        ${cards.join("\n")}
      </div>
    </div>
  `;
}

function buildStudySection(entry: DictionaryEntry) {
  const blocks: string[] = [];

  if (entry.memory_hook?.trim()) {
    blocks.push(`
      <div class="aic-definition-card">
        <strong>Memory hook</strong>
        <div>${formatMultiline(entry.memory_hook)}</div>
      </div>
    `);
  }

  if (entry.study_notes.length) {
    const notes = entry.study_notes
      .map((note) => `<div>· ${formatMultiline(note)}</div>`)
      .join("\n");
    blocks.push(`
      <div class="aic-definition-card">
        <strong>Study notes</strong>
        ${notes}
      </div>
    `);
  }

  if (!blocks.length) {
    return "";
  }

  return `
    <div class="aic-section">
      <div class="aic-section-title">Study</div>
      <div class="aic-stack">
        ${blocks.join("\n")}
      </div>
    </div>
  `;
}

function buildComparisonSection(entry: DictionaryEntry) {
  const comparisons = entry.comparisons ?? [];
  const blocks = comparisons
    .filter((comparison) => comparison.word.trim() && comparison.analysis.trim())
    .map(
      (comparison) => `
        <div class="aic-comparison-card">
          <strong>${escapeHtml(comparison.word)}</strong>
          <div>${formatMultiline(comparison.analysis)}</div>
        </div>
      `
    );

  if (!blocks.length) {
    return "";
  }

  return `
    <div class="aic-section">
      <div class="aic-section-title">Comparisons</div>
      <div class="aic-stack">
        ${blocks.join("\n")}
      </div>
    </div>
  `;
}

function buildBackContent(entry: DictionaryEntry, theme: AnkiCardTheme) {
  const styles = buildCardStyles();
  const themeAttr = resolveCardTheme(theme);
  const sections = [
    buildMeaningsSection(entry),
    buildFormsSection(entry),
    buildStudySection(entry),
    buildComparisonSection(entry),
  ].filter(Boolean);

  const footer = `
    <div class="aic-footer">
      Crafted with Aictionary · ${new Date().toLocaleDateString()}
    </div>
  `;

  return `
    ${styles}
    <div class="aic-theme" data-theme="${themeAttr}">
      <div class="aic-card">
        <div class="aic-word aic-word--small">${escapeHtml(entry.headword ?? "")}</div>
        ${entry.headword_summary?.trim() ? `<div class="aic-definition">${formatMultiline(
          entry.headword_summary
        )}</div>` : ""}
        ${sections.join("\n")}
        ${footer}
      </div>
    </div>
  `.trim();
}

function classifyAnkiError(message: string): Error {
  const normalized = message.toLowerCase();
  if (normalized.includes("cannot reach ankiconnect")) {
    return new AnkiError("unreachable", message);
  }
  if (normalized.includes("collection is not available")) {
    return new AnkiError("collection_unavailable", message);
  }
  if (normalized.includes("cannot create note because it is a duplicate")) {
    return new AnkiError("duplicate", message);
  }
  return new Error(message);
}

async function requestAnki<T, Params = Record<string, unknown>>(
  apiUrl: string,
  payload: AnkiRequestPayload<Params>,
  signal?: AbortSignal
): Promise<T> {
  signal?.throwIfAborted();
  const result = await invoke<AnkiConnectResponse<T>>("anki_request", {
    apiUrl,
    payload,
    customCaPem: getRuntimeNetworkSettings().customCaPem,
  }).catch((error: unknown) => {
    throw classifyAnkiError(error instanceof Error ? error.message : String(error));
  });
  signal?.throwIfAborted();

  if (!result || typeof result !== "object" || !("error" in result) || !("result" in result)) {
    throw new Error("Invalid AnkiConnect response");
  }

  if (result.error) {
    throw classifyAnkiError(result.error);
  }

  return result.result;
}

function isDeckMissingError(message: string) {
  const normalized = message.toLowerCase();
  return (
    normalized.includes("deck was not found") ||
    normalized.includes("no such deck") ||
    normalized.includes("deck does not exist")
  );
}

async function ensureDeckExists(
  apiUrl: string,
  deckName: string,
  signal?: AbortSignal
) {
  try {
    await requestAnki(apiUrl, {
      action: "createDeck",
      version: ANKICONNECT_VERSION,
      params: { deck: deckName },
    }, signal);
  } catch (error) {
    if (
      error instanceof Error &&
      error.message.toLowerCase().includes("deck already exists")
    ) {
      return;
    }

    throw error;
  }
}

/**
 * Whether a note type can hold our cards. AnkiConnect matches field names
 * without regard to case and silently drops the ones it does not know, and
 * Anki refuses a note whose first field is empty.
 */
async function acceptsCards(
  apiUrl: string,
  modelName: string,
  signal?: AbortSignal
) {
  const fields = await requestAnki<string[]>(apiUrl, {
    action: "modelFieldNames",
    version: ANKICONNECT_VERSION,
    params: { modelName },
  }, signal);
  const names = fields.map((field) => field.toLowerCase());

  return (
    names[0] === FRONT_FIELD.toLowerCase() &&
    names.includes(BACK_FIELD.toLowerCase())
  );
}

async function createAppNoteType(apiUrl: string, signal?: AbortSignal) {
  try {
    await requestAnki(apiUrl, {
      action: "createModel",
      version: ANKICONNECT_VERSION,
      params: {
        modelName: APP_NOTE_TYPE,
        inOrderFields: [FRONT_FIELD, BACK_FIELD],
        cardTemplates: [
          {
            Name: "Card 1",
            Front: `{{${FRONT_FIELD}}}`,
            Back: `{{FrontSide}}\n\n<hr id=answer>\n\n{{${BACK_FIELD}}}`,
          },
        ],
      },
    }, signal);
  } catch (error) {
    // The popup and the main window can both be saving a first card.
    if (
      error instanceof Error &&
      error.message.toLowerCase().includes("model name already exists")
    ) {
      return;
    }

    throw error;
  }
}

/** Pick the note type to save to, creating the app's own when none fits. */
async function resolveNoteType(apiUrl: string, signal?: AbortSignal) {
  const existing = await requestAnki<string[]>(apiUrl, {
    action: "modelNames",
    version: ANKICONNECT_VERSION,
  }, signal);

  for (const candidate of [APP_NOTE_TYPE, STOCK_NOTE_TYPE]) {
    if (
      existing.includes(candidate) &&
      (await acceptsCards(apiUrl, candidate, signal))
    ) {
      return candidate;
    }
  }

  if (existing.includes(APP_NOTE_TYPE)) {
    throw new AnkiError(
      "note_type_incompatible",
      `The "${APP_NOTE_TYPE}" note type needs "${FRONT_FIELD}" as its first field and a "${BACK_FIELD}" field.`
    );
  }

  await createAppNoteType(apiUrl, signal);
  return APP_NOTE_TYPE;
}

export async function addEntryToAnki(
  entry: DictionaryEntry,
  options?: AddEntryOptions
) {
  const runtimeSettings = getRuntimeAnkiSettings();
  const settings: AnkiSettings = {
    ...runtimeSettings,
    ...options?.settingsOverride,
  } as AnkiSettings;

  const apiUrl = settings.apiUrl?.trim();
  const deckName = settings.deckName?.trim();

  if (!apiUrl || !deckName) {
    throw new Error("Incomplete Anki configuration");
  }

  if (!entry.headword?.trim()) {
    throw new Error("Missing word definition");
  }

  const cardTheme = resolveCardTheme(settings.cardTheme);
  const front = buildFrontContent(entry, cardTheme);
  const back = buildBackContent(entry, cardTheme);

  const modelName = await resolveNoteType(apiUrl, options?.signal);

  const payload: AnkiRequestPayload<{ note: Record<string, unknown> }> = {
    action: "addNote",
    version: ANKICONNECT_VERSION,
    params: {
      note: {
        deckName,
        modelName,
        fields: {
          [FRONT_FIELD]: front,
          [BACK_FIELD]: back,
        },
        options: {
          allowDuplicate: false,
        },
        tags: ["aictionary", "ai"],
      },
    },
  };

  const request = () => requestAnki<number | null>(apiUrl, payload, options?.signal);

  try {
    return await request();
  } catch (error) {
    if (error instanceof Error && isDeckMissingError(error.message)) {
      await ensureDeckExists(apiUrl, deckName, options?.signal);
      return await request();
    }

    throw error;
  }
}
