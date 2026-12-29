import { beforeEach, describe, expect, mock, test } from "bun:test";
import type { DictionaryEntry } from "../src/shared/types/dictionary";

type Call = { action: string; params?: any };

/** A stand-in for AnkiConnect that keeps note types and decks like Anki does. */
class FakeAnki {
  calls: Call[] = [];
  models: Record<string, string[]> = {};
  decks = new Set<string>(["Words"]);
  notes: any[] = [];
  /** Another window creating the note type between our check and our request. */
  createdElsewhere = false;

  handle({ action, params }: Call): unknown {
    this.calls.push({ action, params });
    switch (action) {
      case "modelNames":
        return Object.keys(this.models);
      case "modelFieldNames":
        return this.models[params.modelName];
      case "createModel":
        if (this.createdElsewhere) this.models[params.modelName] = params.inOrderFields;
        if (this.models[params.modelName]) throw new Error("Model name already exists");
        this.models[params.modelName] = params.inOrderFields;
        return {};
      case "createDeck":
        this.decks.add(params.deck);
        return 1;
      case "addNote": {
        const { note } = params;
        if (!this.models[note.modelName]) throw new Error(`model was not found: ${note.modelName}`);
        if (!this.decks.has(note.deckName)) throw new Error(`deck was not found: ${note.deckName}`);
        this.notes.push(note);
        return this.notes.length;
      }
    }
    throw new Error("unsupported action");
  }
}

let anki: FakeAnki;
let failWith: ((action: string) => string | undefined) | undefined;
let rejectWith: string | undefined;

mock.module("@tauri-apps/api/core", () => ({
  isTauri: () => true,
  Channel: class {},
  invoke: async (_command: string, args: any) => {
    if (rejectWith) throw rejectWith;
    const forced = failWith?.(args.payload.action);
    if (forced) return { result: null, error: forced };
    try {
      return { result: anki.handle(args.payload), error: null };
    } catch (error) {
      return { result: null, error: (error as Error).message };
    }
  },
}));

const { addEntryToAnki, AnkiError } = await import("../src/shared/services/anki-service");

const entry = {
  headword: "apple",
  headword_summary: "a fruit",
  pos_groups: [],
  study_notes: [],
} as unknown as DictionaryEntry;
const save = (deckName = "Words") =>
  addEntryToAnki(entry, {
    settingsOverride: { apiUrl: "http://127.0.0.1:8765", deckName, cardTheme: "light" },
  });
const codeOf = async (attempt: Promise<unknown>) => {
  const error = await attempt.then(() => undefined, (reason: unknown) => reason);
  expect(error).toBeInstanceOf(AnkiError);
  return (error as InstanceType<typeof AnkiError>).code;
};

beforeEach(() => {
  anki = new FakeAnki();
  failWith = undefined;
  rejectWith = undefined;
});

describe("saving to Anki", () => {
  test("creates its own note type in an Anki that is not in English", async () => {
    anki.models = { 问答题: ["正面", "背面"], 填空题: ["文字", "背面额外"] };
    await save();
    await save();
    expect(anki.models.AIctionary).toEqual(["Front", "Back"]);
    expect(anki.calls.filter((call) => call.action === "createModel")).toHaveLength(1);
    expect(anki.notes.map((note) => note.modelName)).toEqual(["AIctionary", "AIctionary"]);
    expect(anki.notes[0].fields.Front).toContain("apple");
    expect(anki.notes[0].fields.Back).toContain("a fruit");
  });

  test("keeps using Basic where it exists, so duplicates are still found", async () => {
    anki.models = { Basic: ["Front", "Back"] };
    await save();
    expect(anki.notes[0].modelName).toBe("Basic");
    expect(Object.keys(anki.models)).toEqual(["Basic"]);
  });

  test("stays with its own note type when a Basic appears later", async () => {
    anki.models = { Basic: ["Front", "Back"], AIctionary: ["Front", "Back", "Notes"] };
    await save();
    expect(anki.notes[0].modelName).toBe("AIctionary");
  });

  test("does not save into a Basic with other fields", async () => {
    for (const fields of [["Question", "Answer"], ["Id", "Front", "Back"]]) {
      anki = new FakeAnki();
      anki.models = { Basic: fields };
      await save();
      expect(anki.notes[0].modelName).toBe("AIctionary");
    }
  });

  test("accepts the note type when another window created it first", async () => {
    anki.createdElsewhere = true;
    await save();
    expect(anki.notes[0].modelName).toBe("AIctionary");
  });

  test("still creates a missing deck", async () => {
    anki.models = { 问答题: ["正面", "背面"] };
    await save("New deck");
    expect(anki.decks.has("New deck")).toBe(true);
    expect(anki.notes).toHaveLength(1);
  });

  test("names the failures a user can fix", async () => {
    anki.models = { AIctionary: ["Word", "Meaning"] };
    expect(await codeOf(save())).toBe("note_type_incompatible");

    anki.models = { Basic: ["Front", "Back"] };
    failWith = (action) =>
      action === "addNote" ? "cannot create note because it is a duplicate" : undefined;
    expect(await codeOf(save())).toBe("duplicate");

    failWith = () => "collection is not available";
    expect(await codeOf(save())).toBe("collection_unavailable");

    rejectWith = "Cannot reach AnkiConnect. Open Anki and enable the AnkiConnect add-on: refused";
    expect(await codeOf(save())).toBe("unreachable");
  });
});
