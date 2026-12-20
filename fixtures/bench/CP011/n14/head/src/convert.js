const GRAMS_PER_OUNCE = 28.349523125;

function gramsToOunces(grams) {
  return Math.round((grams / GRAMS_PER_OUNCE) * 1000) / 1000;
}

function ouncesToGrams(ounces) {
  return Math.round(ounces * GRAMS_PER_OUNCE * 1000) / 1000;
}

module.exports = { gramsToOunces, ouncesToGrams };
