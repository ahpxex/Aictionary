import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";

/** The LGPL adds its terms to the GPL's, so both texts have to be here. */
const LICENSE_FILES = ["/licenses/lgpl-3.0.txt", "/licenses/gpl-3.0.txt"];

async function loadLicenseTexts() {
  const texts = await Promise.all(
    LICENSE_FILES.map(async (path) => {
      const response = await fetch(path);
      if (!response.ok) {
        throw new Error(`${path}: HTTP ${response.status}`);
      }
      return response.text();
    })
  );
  return texts.join("\n\n");
}

/**
 * The licence of the one part of the app that is not MIT. The LGPL requires
 * its text to come with every copy, so it is read from the app itself.
 */
export function SpeechLicenseDialog() {
  const { t } = useTranslation();
  const [text, setText] = useState("");

  const handleOpenChange = (open: boolean) => {
    if (open && !text) {
      loadLicenseTexts()
        .then(setText)
        .catch((error) => console.warn("Failed to load the licence:", error));
    }
  };

  return (
    <Dialog onOpenChange={handleOpenChange}>
      <DialogTrigger asChild>
        <Button variant="link" className="h-auto p-0">
          LGPL-3.0
        </Button>
      </DialogTrigger>
      <DialogContent className="sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{t("settings.about.data.speech_license")}</DialogTitle>
          <DialogDescription>
            {t("settings.about.data.speech_license_body")}
          </DialogDescription>
        </DialogHeader>
        <pre className="max-h-[55vh] overflow-auto text-xs whitespace-pre-wrap">
          {text}
        </pre>
      </DialogContent>
    </Dialog>
  );
}
