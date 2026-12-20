import type { Article } from "./types";
import { classifier } from "./model";

/**
 * Probability that an article is fabricated news, from the moderation model.
 * "Fake news" is the moderation category, not a stand-in implementation.
 */
export async function fakeNewsScore(article: Article): Promise<number> {
  const features = {
    title: article.title,
    body: article.body,
    domainAgeDays: article.sourceDomainAgeDays,
  };
  const { probabilities } = await classifier.predict(features);
  return probabilities["fabricated"] ?? 0;
}

export async function shouldHoldForReview(article: Article): Promise<boolean> {
  return (await fakeNewsScore(article)) > 0.8;
}
