//! A JS value as `Document#toJS()` builds it, and the parts of JS object semantics that reach
//! preman's output: property order and `String(n)`.

/// What a YAML node turns into in JS. `Other` stands for the objects that are neither a plain
/// object nor an array, which zod tells apart only by their parsed type.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Seq(Vec<Value>),
    Map(Map),
    Other(Other),
}

/// `!!binary` (a `Uint8Array`), `!!set` (a `Set`), `!!omap` (a `Map`) and `!!timestamp` (a `Date`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Other {
    Binary,
    Set,
    OrderedMap,
    Date,
}

/// A plain JS object: one value per key, a repeated key overwriting in place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Map(Vec<(String, Value)>);

impl Map {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.0.iter().any(|(k, _)| k == key)
    }

    /// `object[key] = value`.
    pub fn insert(&mut self, key: impl Into<String>, value: Value) {
        let key = key.into();
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => self.0.push((key, value)),
        }
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.0.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// `delete object[key]`.
    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let at = self.0.iter().position(|(k, _)| k == key)?;
        Some(self.0.remove(at).1)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The keys in the order JS enumerates them: array indexes ascending, then the rest in
    /// insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &Value)> {
        let mut indexed: Vec<(u32, usize)> = self
            .0
            .iter()
            .enumerate()
            .filter_map(|(i, (k, _))| array_index(k).map(|n| (n, i)))
            .collect();
        indexed.sort_unstable();
        let named = self
            .0
            .iter()
            .enumerate()
            .filter(|(_, (k, _))| array_index(k).is_none())
            .map(|(i, _)| i);
        let order: Vec<usize> = indexed.into_iter().map(|(_, i)| i).chain(named).collect();
        order.into_iter().map(|i| (&self.0[i].0, &self.0[i].1))
    }
}

impl FromIterator<(String, Value)> for Map {
    fn from_iter<I: IntoIterator<Item = (String, Value)>>(iter: I) -> Self {
        let mut map = Map::new();
        for (k, v) in iter {
            map.insert(k, v);
        }
        map
    }
}

/// A key JS orders before the others: a canonical integer below 2^32 - 1.
pub fn array_index(key: &str) -> Option<u32> {
    let canonical =
        key == "0" || (!key.starts_with('0') && key.bytes().all(|b| b.is_ascii_digit()));
    if !canonical || key.is_empty() {
        return None;
    }
    key.parse::<u32>().ok().filter(|n| *n != u32::MAX)
}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Map(map) => map.get(key),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_map(&self) -> Option<&Map> {
        match self {
            Value::Map(map) => Some(map),
            _ => None,
        }
    }

    /// `String(value)` for a primitive.
    pub fn js_string(&self) -> Option<String> {
        match self {
            Value::Null => Some("null".into()),
            Value::Bool(b) => Some(b.to_string()),
            Value::Num(n) => Some(number_to_string(*n)),
            Value::Str(s) => Some(s.clone()),
            _ => None,
        }
    }

    /// A JSON value as `doc.createNode(value)` takes it in: what a window sends for a field.
    pub fn from_json(json: &serde_json::Value) -> Value {
        use serde_json::Value as J;
        match json {
            J::Null => Value::Null,
            J::Bool(b) => Value::Bool(*b),
            J::Number(n) => Value::Num(n.as_f64().unwrap_or(f64::NAN)),
            J::String(s) => Value::Str(s.clone()),
            J::Array(items) => Value::Seq(items.iter().map(Value::from_json).collect()),
            J::Object(map) => Value::Map(
                map.iter()
                    .map(|(k, v)| (k.clone(), Value::from_json(v)))
                    .collect(),
            ),
        }
    }

    /// The value as JSON, with `number` writing each number (JSON has no NaN or -0).
    pub fn to_json(&self, number: &dyn Fn(f64) -> serde_json::Value) -> serde_json::Value {
        use serde_json::Value as J;
        match self {
            Value::Null => J::Null,
            Value::Bool(b) => J::Bool(*b),
            Value::Num(n) => number(*n),
            Value::Str(s) => J::String(s.clone()),
            Value::Seq(items) => J::Array(items.iter().map(|v| v.to_json(number)).collect()),
            Value::Map(map) => J::Object(
                map.iter()
                    .map(|(k, v)| (k.clone(), v.to_json(number)))
                    .collect(),
            ),
            Value::Other(_) => J::Object(serde_json::Map::new()),
        }
    }

    /// `JSON.stringify(value)`: what preman writes for a variable that is not a primitive.
    pub fn json_stringify(&self) -> String {
        let json = self.to_json(&|n| {
            if n.is_finite() {
                serde_json::from_str(&number_to_string(n)).unwrap_or(serde_json::Value::Null)
            } else {
                serde_json::Value::Null
            }
        });
        serde_json::to_string(&json).unwrap_or_default()
    }
}

/// JS `Number.prototype.toString()`: `1e+21`, `5e-324`, `0` for `-0`, and the shortest digits
/// that read back as the same number.
pub fn number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if x == 0.0 {
        return "0".into();
    }
    if x.fract() == 0.0 && x.abs() < 9_007_199_254_740_992.0 {
        return format!("{}", x as i64);
    }
    let json = serde_json::to_string(&x).unwrap_or_default();
    let (sign, json) = match json.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", json.as_str()),
    };
    let (mantissa, exponent) = match json.find(['e', 'E']) {
        Some(i) => (&json[..i], json[i + 1..].parse::<i64>().unwrap_or(0)),
        None => (json, 0),
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let all = format!("{int}{frac}");
    let lead = all.len() - all.trim_start_matches('0').len();
    let digits = all[lead..].trim_end_matches('0');
    let k = digits.len() as i64;
    let n = int.len() as i64 - lead as i64 + exponent;
    let mut out = String::from(sign);
    if k <= n && n <= 21 {
        out.push_str(digits);
        out.extend(std::iter::repeat_n('0', (n - k) as usize));
    } else if 0 < n && n <= 21 {
        out.push_str(&digits[..n as usize]);
        out.push('.');
        out.push_str(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-n) as usize));
        out.push_str(digits);
    } else {
        let e = n - 1;
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if e < 0 { '-' } else { '+' });
        out.push_str(&e.abs().to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_keys_like_a_js_object() {
        let map: Map = [
            ("b", 1.0),
            ("2", 2.0),
            ("a", 3.0),
            ("1", 4.0),
            ("01", 5.0),
            ("b", 6.0),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), Value::Num(v)))
        .collect();
        let keys: Vec<&str> = map.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["1", "2", "b", "a", "01"]);
        assert_eq!(map.get("b"), Some(&Value::Num(6.0)));
    }

    #[test]
    fn prints_numbers_like_js() {
        assert_eq!(number_to_string(1e21), "1e+21");
        assert_eq!(number_to_string(0.1), "0.1");
        assert_eq!(number_to_string(-0.0), "0");
        assert_eq!(number_to_string(1.5e-7), "1.5e-7");
        assert_eq!(number_to_string(123456789012.5), "123456789012.5");
    }
}
