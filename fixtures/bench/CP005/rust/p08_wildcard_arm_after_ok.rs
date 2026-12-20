use std::collections::HashMap;

#[derive(Debug)]
pub struct Rate {
    pub currency: String,
    pub value: f64,
}

pub fn load_rates(lines: &[&str]) -> HashMap<String, f64> {
    let mut rates = HashMap::new();
    for line in lines {
        match parse_rate(line) {
            Ok(rate) => {
                rates.insert(rate.currency, rate.value);
            }
            _ => {}
        }
    }
    rates
}

fn parse_rate(line: &str) -> Result<Rate, String> {
    let (cur, val) = line.split_once('=').ok_or_else(|| format!("bad line: {line}"))?;
    let value = val.trim().parse::<f64>().map_err(|e| e.to_string())?;
    Ok(Rate { currency: cur.trim().to_string(), value })
}
