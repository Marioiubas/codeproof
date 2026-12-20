const SUBJECTS: Record<string, string> = {
  en: "You're invited",
  de: "Sie sind eingeladen",
  fr: "Vous êtes invité",
};

export function subjectFor(locale: string | undefined): string {
  if (locale && locale in SUBJECTS) {
    return SUBJECTS[locale];
  }
  return SUBJECTS.en;
}
