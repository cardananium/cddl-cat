//! This module contains code to validate serialized data.
//!
//! More precisely, it validates data that can be represented by [`Value`] trees.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::convert::TryInto;
use std::mem::discriminant;
use std::sync::LazyLock;

use crate::context::LookupContext;
use crate::ivt::*;
use crate::normalize::normalize_size_range;
use crate::path::LocationPath;
use crate::util::{mismatch, mismatch_at, ValidateError, ValidateResult};
use crate::value::Value;

// A map from generic parameter name to the type being used here.
#[derive(Clone, Debug, Default)]
struct GenericMap<'a> {
    map: HashMap<String, &'a Node>,
    // Because we captured this map at a previous time, we may need to look up
    // generic types from that previous context.  We carry a copy of that
    // Context with us to do those lookups.
    past_ctx: Option<&'a Context<'a>>,
}

#[derive(Clone)]
struct Context<'a> {
    lookup: &'a dyn LookupContext,
    generic_map: GenericMap<'a>,
    depth: u32,
    path: LocationPath,
    embedded_cbor: u32,
}

impl std::fmt::Debug for Context<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("generic_map", &self.generic_map)
            .field("path", &self.path)
            .finish()
    }
}

struct NodeContext<'a> {
    node: &'a Node,
    ctx: Context<'a>,
}

static EMPTY_TYPE_SOCKET: LazyLock<RuleDef> = LazyLock::new(|| RuleDef {
    generic_parms: Vec::new(),
    node: Node::Choice(Choice {
        options: Vec::new(),
    }),
});

static EMPTY_GROUP_SOCKET: LazyLock<RuleDef> = LazyLock::new(|| RuleDef {
    generic_parms: Vec::new(),
    node: Node::Group(Group {
        members: vec![Node::Choice(Choice {
            options: Vec::new(),
        })],
    }),
});

impl<'a> Context<'a> {
    // Set a maximum depth, to avoid infinite recursion in the case of
    // circular rule references.
    const MAX_DEPTH: u32 = 50;

    fn inc_depth(&self) -> TempResult<u32> {
        if self.depth >= Self::MAX_DEPTH {
            Err(ValidateError::Structural("hit recursion limit".into()))
        } else {
            Ok(self.depth + 1)
        }
    }

    // `lookup_rule` will first do a search for a local generic parameter name
    // first, followed by a lookup for a rule by that name.

    // To give an example:
    //     IP = [u8, u8, u8, u8]
    //     PORT = u16
    //     socket = [IP, PORT]
    //     conn<IP> = [name, socket, IP] # This is the generic parm IP not the rule IP.
    //
    // While validating "conn" we have a Context with a generic mapping for "IP".
    // As soon as we traverse into "socket", we need for there to be a new context,
    // where no "IP" exists (so we'll do the rule lookup instead).
    //
    fn lookup_rule(&'a self, rule: &'a Rule) -> TempResult<NodeContext<'a>> {
        // First, check to see if the "rule name" is actually a generic parameter.
        // TODO: this would be a lot easier if this were pre-processed by the flattener
        // so that "rule lookup" and "generic type lookup" were two separate Node variants.
        let generic_node: Option<&'a Node> = self.generic_map.map.get(&rule.name).cloned();
        if let Some(node) = generic_node {
            // If we stored a past_ctx along with the generic args, then pass that
            // context along with the node that is substituting for this generic
            // parameter name.  Otherwise, return a new blank Context.
            let ctx = match self.generic_map.past_ctx {
                Some(ctx) => ctx.clone(),
                None => self.blank()?,
            };
            return Ok(NodeContext { node, ctx });
        }

        let rule_def: &RuleDef = match self.lookup.lookup_rule(&rule.name) {
            Ok(rule_def) => rule_def,
            Err(ValidateError::MissingRule(_)) if rule.name.starts_with("$$") => {
                &EMPTY_GROUP_SOCKET
            }
            Err(ValidateError::MissingRule(_)) if rule.name.starts_with('$') => &EMPTY_TYPE_SOCKET,
            Err(err) => return Err(err),
        };

        // Create a new context containing a new generic parameter map.
        let ctx = self.derive(rule_def, rule)?;

        Ok(NodeContext {
            node: &rule_def.node,
            ctx,
        })
    }

    // Create a new blank Context (with no parameter map)
    fn blank(&self) -> TempResult<Context<'a>> {
        Ok(Context {
            lookup: self.lookup,
            generic_map: GenericMap::default(),
            depth: self.inc_depth()?,
            path: self.path.clone(),
            embedded_cbor: self.embedded_cbor,
        })
    }

    // Create a new Context, with optional generic parameter map.
    fn derive(&'a self, rule_def: &'a RuleDef, rule: &'a Rule) -> TempResult<Context<'a>> {
        let parms_len = rule_def.generic_parms.len();
        let args_len = rule.generic_args.len();
        if parms_len != args_len {
            // Wrong number of generic arguments
            return Err(ValidateError::GenericError);
        }

        // Zip the two Vecs:
        // 1. rule_def.generic_parms
        // 2. rule.generic_args
        // and put them into a HashMap so we can do lookups from parm -> arg.
        let map: HashMap<String, &'a Node> = rule_def
            .generic_parms
            .iter()
            .cloned()
            .zip(rule.generic_args.iter())
            .collect();

        let generic_map = GenericMap {
            map,
            past_ctx: Some(self),
        };

        Ok(Context {
            lookup: self.lookup,
            generic_map,
            depth: self.inc_depth()?,
            path: self.path.clone(),
            embedded_cbor: self.embedded_cbor,
        })
    }

    fn at_array_index(&self, index: usize) -> Context<'a> {
        Context {
            lookup: self.lookup,
            generic_map: self.generic_map.clone(),
            depth: self.depth,
            path: self.path.with_array_index(index),
            embedded_cbor: self.embedded_cbor,
        }
    }

    fn at_map_key(&self, key: &Value) -> Context<'a> {
        Context {
            lookup: self.lookup,
            generic_map: self.generic_map.clone(),
            depth: self.depth,
            path: self.path.with_map_key(key),
            embedded_cbor: self.embedded_cbor,
        }
    }

    fn mismatch<E: Into<String>>(&self, expected: E) -> ValidateError {
        let error = if self.path.is_empty() {
            mismatch(expected)
        } else {
            mismatch_at(expected, self.path.clone())
        };
        if self.embedded_cbor > 0 {
            error.mark_embedded_cbor(self.embedded_cbor)
        } else {
            error
        }
    }

    fn path(&self) -> Option<LocationPath> {
        (!self.path.is_empty()).then(|| self.path.clone())
    }

    fn in_embedded_cbor(&self) -> Context<'a> {
        Context {
            lookup: self.lookup,
            generic_map: self.generic_map.clone(),
            depth: self.depth,
            path: self.path.clone(),
            embedded_cbor: self.embedded_cbor + 1,
        }
    }
}

fn expected_map_key<'a>(ctx: &'a Context<'a>, node: &'a Node) -> Option<Value> {
    match node {
        Node::Literal(literal) => Some(Value::from(literal)),
        Node::KeyValue(kv) => expected_map_key(ctx, &kv.key),
        Node::Occur(occur) => expected_map_key(ctx, &occur.node),
        Node::Rule(rule) => {
            let answer = ctx.lookup_rule(rule).ok()?;
            expected_map_key(&answer.ctx, answer.node)
        }
        _ => None,
    }
}

#[allow(dead_code, reason = "Prevent warnings if all features are disabled")]
pub(crate) fn do_validate(
    value: &Value,
    rule_def: &RuleDef,
    ctx: &dyn LookupContext,
) -> ValidateResult {
    // If the rule_def passed in requires generic parameters, we should
    // return an error, because we don't have any way to specify them.
    if !rule_def.generic_parms.is_empty() {
        return Err(ValidateError::GenericError);
    }

    let ctx = Context {
        lookup: ctx,
        generic_map: GenericMap::default(),
        depth: 0,
        path: LocationPath::default(),
        embedded_cbor: 0,
    };
    let node = &rule_def.node;
    validate(value, node, &ctx)
}

type ValueMap = BTreeMap<Value, Value>;

// A Result that returns some temporary value.
type TempResult<T> = Result<T, ValidateError>;

/// This struct allows us to maintain a map that is consumed during validation.
struct WorkingMap {
    map: ValueMap,
    // A stack of lists; each list contains maybe-discarded elements,
    // in (key, value) form.
    snaps: VecDeque<VecDeque<(Value, Value)>>,
}

impl WorkingMap {
    /// Makes a copy of an existing map's table.
    fn new(value_map: &ValueMap) -> WorkingMap {
        WorkingMap {
            map: value_map.clone(),
            snaps: VecDeque::new(),
        }
    }

    // When we start speculatively matching map elements (e.g. in a Choice
    // or Occur containing groups), we may fail the match partway through, and
    // need to rewind to the most recent snapshot.
    //
    // It's possible for nested snapshots to exist; for example if we have a
    // group-of-choices nested inside a group-of-choices.
    //
    // If one array is nested inside another, the inner array will get its
    // own WorkingArray so snapshots aren't necessary in that case.
    fn snapshot(&mut self) {
        self.snaps.push_back(VecDeque::new());
    }

    // Restore the map to the point when we last called snapshot()
    fn rewind(&mut self) {
        // If validate code is implemented correctly, then unwrap() should
        // never panic.
        let mut top_snap = self.snaps.pop_back().unwrap();
        // Drain the elements (order not important), and insert them back into
        // the working map.
        self.map.extend(top_snap.drain(..));
    }

    // We completed a match, so we can retire the most recent snapshot.
    fn commit(&mut self) {
        // If validate code is implemented correctly, then unwrap() should
        // never panic.
        // This throws away the list that was popped; those values were
        // successfully matched and are no longer needed.
        self.snaps.pop_back().unwrap();
    }

    // Peek at the value correspending to a given key (if any)
    fn peek_at(&self, key: &Value) -> Option<&Value> {
        self.map.get(key)
    }

    // Remove a value from the working map.
    // If there is an active snapshot, stash the key/value pair there until
    // we're certain we've matched the entire group.
    fn remove(&mut self, key: &Value) {
        // If validate code is implemented correctly, then unwrap() should
        // never panic (we've already peeked at this value in order to match
        // it.)
        let value = self.map.remove(key).unwrap();
        // If there is a current snapshot, preserve this element
        // for later rewind.
        if let Some(snap) = self.snaps.back_mut() {
            snap.push_back((key.clone(), value));
        }
    }
}

/// This struct allows us to maintain a copy of an array that is consumed
/// during validation.
#[derive(Debug)]
struct WorkingArray {
    // The elements in the Value Array
    array: VecDeque<Value>,
    // A stack of lists; each list contains maybe-discarded elements.
    snaps: VecDeque<ArraySnapshot>,
    offset: usize,
}

#[derive(Debug)]
struct ArraySnapshot {
    offset: usize,
    values: VecDeque<Value>,
}

impl WorkingArray {
    /// Makes a copy of an existing map's table.
    fn new(array: &[Value]) -> WorkingArray {
        let deque: VecDeque<Value> = array.iter().cloned().collect();
        WorkingArray {
            array: deque,
            snaps: VecDeque::new(),
            offset: 0,
        }
    }

    // When we start speculatively matching array elements (e.g. in a Choice
    // or Occur containing groups), we may fail the match partway through, and
    // need to rewind to the most recent snapshot.
    //
    // It's possible for nested snapshots to exist; for example if we have a
    // group-of-choices nested inside a group-of-choices.
    //
    // If one array is nested inside another, the inner array will get its
    // own WorkingArray so snapshots aren't necessary in that case.
    fn snapshot(&mut self) {
        self.snaps.push_back(ArraySnapshot {
            offset: self.offset,
            values: VecDeque::new(),
        });
    }

    // Restore the array to the point when we last called snapshot()
    fn rewind(&mut self) {
        // If validate code is implemented correctly, then unwrap() should
        // never panic.
        let mut top_snap = self.snaps.pop_back().unwrap();
        self.offset = top_snap.offset;
        // drain the elements in LIFO order, and push them back into
        // the working array.
        for element in top_snap.values.drain(..).rev() {
            self.array.push_front(element);
        }
    }

    // We completed a match, so we can retire the most recent snapshot.
    fn commit(&mut self) {
        // If validate code is implemented correctly, then unwrap() should
        // never panic.
        // This throws away the list that was popped; those values were
        // successfully matched and are no longer needed.
        self.snaps.pop_back().unwrap();
    }

    // Peek at the front of the working array.
    fn peek_front(&self) -> Option<&Value> {
        self.array.front()
    }

    // Remove an element from the working array.
    // If there is an active snapshot, stash the element there until we're
    // certain we've matched the entire group.
    fn pop_front(&mut self) {
        // If validate code is implemented correctly, then unwrap() should
        // never panic (we've already peeked at this value in order to match
        // it.)
        let element = self.array.pop_front().unwrap();
        // If there is a current snapshot, preserve this element
        // for later rewind.
        if let Some(snap) = self.snaps.back_mut() {
            snap.values.push_back(element);
        }
        self.offset += 1;
    }

    fn current_index(&self) -> usize {
        self.offset
    }
}

// This is the main validation dispatch function.
// It tries to match a Node and a Value, recursing as needed.
#[allow(
    dead_code,
    reason = "Prevent warnings if both ciborium and serde_json are disabled"
)]
fn validate(value: &Value, node: &Node, ctx: &Context) -> ValidateResult {
    match node {
        Node::Literal(l) => validate_literal(l, value, ctx),
        Node::PreludeType(p) => validate_prelude_type(*p, value, ctx),
        Node::Choice(c) => validate_choice(c, value, ctx),
        Node::Map(m) => validate_map(m, value, ctx),
        Node::Array(a) => validate_array(a, value, ctx),
        Node::Tagged(tagged) => validate_tagged(tagged, value, ctx),
        Node::Representation(repr) => validate_representation(repr, value, ctx),
        Node::Rule(r) => validate_rule(r, value, ctx),
        Node::Group(g) => validate_standalone_group(g, value, ctx),
        Node::KeyValue(_) => Err(ValidateError::Structural("unexpected KeyValue".into())),
        Node::Occur(_) => Err(ValidateError::Structural("unexpected Occur".into())),
        Node::Unwrap(_) => Err(ValidateError::Structural("unexpected Unwrap".into())),
        Node::Range(r) => validate_range(r, value, ctx),
        Node::Control(ctl) => validate_control(ctl, value, ctx),
        Node::Choiceify(r) => validate_choiceify(r, value, ctx),
        Node::ChoiceifyInline(a) => validate_choiceify_inline(a, value, ctx),
    }
}

// Perform map key search.
// Some keys (literal values) can be found with a fast search, while
// others may require a linear search.
fn validate_map_key<'a>(
    value_map: &'a mut WorkingMap,
    node: &Node,
    ctx: &Context,
) -> TempResult<(Value, &'a Value)> {
    match node {
        Node::Literal(l) => map_search_literal(l, value_map, ctx),
        _ => map_search(node, value_map, ctx),
    }
}

/// Validate a `Choice` containing an arbitrary number of "option" nodes.
///
/// If any of the options matches, this validation is successful.
fn validate_choice(choice: &Choice, value: &Value, ctx: &Context) -> ValidateResult {
    for node in &choice.options {
        match validate(value, node, ctx) {
            Ok(()) => {
                return Ok(());
            }
            Err(e) => {
                // Only fail if the error is considered fatal.
                // Otherwise, we'll keep trying other options.
                if e.is_fatal() {
                    return Err(e);
                }
            }
        }
    }
    let expected = format!("choice of {}", choice.options.len());
    Err(ctx.mismatch(expected))
}

/// Validate a `Rule` reference
///
/// Seek out the right `Node` and `Context`, and recurse.
fn validate_rule(rule: &Rule, value: &Value, ctx: &Context) -> ValidateResult {
    let answer = ctx.lookup_rule(rule)?;
    validate(value, answer.node, &answer.ctx)
}

/// Create a `Value` from a `Literal`.
impl From<&Literal> for Value {
    fn from(l: &Literal) -> Value {
        match l {
            Literal::Bool(b) => Value::Bool(*b),
            Literal::Int(i) => Value::Integer(*i),
            Literal::Float(f) => Value::from_float(*f),
            Literal::Text(t) => Value::Text(t.clone()),
            Literal::Bytes(b) => Value::Bytes(b.clone()),
        }
    }
}

fn validate_literal(literal: &Literal, value: &Value, ctx: &Context) -> ValidateResult {
    if *value == Value::from(literal) {
        return Ok(());
    }
    Err(ctx.mismatch(format!("{}", literal)))
}

fn validate_tagged(tagged: &Tagged, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Tagged(actual_tag, inner) => {
            if let Some(expected_tag) = tagged.tag {
                if *actual_tag != expected_tag {
                    return Err(ctx.mismatch(format!("{}", tagged)));
                }
            }
            match &tagged.item {
                Some(item) => validate(inner, item, ctx),
                None => Ok(()),
            }
        }
        _ => Err(ctx.mismatch(format!("{}", tagged))),
    }
}

fn validate_representation(repr: &Representation, value: &Value, ctx: &Context) -> ValidateResult {
    match repr.major {
        None => Ok(()),
        Some(0) => validate_repr_uint(repr.ai, value, ctx, repr),
        Some(1) => validate_repr_nint(repr.ai, value, ctx, repr),
        Some(2) => validate_repr_bytes(repr.ai, value, ctx, repr),
        Some(3) => validate_repr_text(repr.ai, value, ctx, repr),
        Some(4) => validate_repr_array(repr.ai, value, ctx, repr),
        Some(5) => validate_repr_map(repr.ai, value, ctx, repr),
        Some(6) => validate_repr_tag(repr.ai, value, ctx, repr),
        Some(7) => validate_repr_simple(repr.ai, value, ctx, repr),
        Some(_) => Err(ctx.mismatch(format!("{}", repr))),
    }
}

fn validate_repr_uint(
    ai: Option<u64>,
    value: &Value,
    ctx: &Context,
    repr: &Representation,
) -> ValidateResult {
    match value {
        Value::Integer(integer) if *integer >= 0 => {
            if ai_matches_unsigned(ai, *integer as u128) {
                Ok(())
            } else {
                Err(ctx.mismatch(format!("{}", repr)))
            }
        }
        _ => Err(ctx.mismatch(format!("{}", repr))),
    }
}

fn validate_repr_nint(
    ai: Option<u64>,
    value: &Value,
    ctx: &Context,
    repr: &Representation,
) -> ValidateResult {
    match value {
        Value::Integer(integer) if *integer < 0 => {
            let encoded = (-1 - *integer) as u128;
            if ai_matches_unsigned(ai, encoded) {
                Ok(())
            } else {
                Err(ctx.mismatch(format!("{}", repr)))
            }
        }
        _ => Err(ctx.mismatch(format!("{}", repr))),
    }
}

fn validate_repr_bytes(
    ai: Option<u64>,
    value: &Value,
    ctx: &Context,
    repr: &Representation,
) -> ValidateResult {
    match value {
        Value::Bytes(bytes) if ai_matches_length(ai, bytes.len()) => Ok(()),
        Value::Bytes(_) => Err(ctx.mismatch(format!("{}", repr))),
        _ => Err(ctx.mismatch(format!("{}", repr))),
    }
}

fn validate_repr_text(
    ai: Option<u64>,
    value: &Value,
    ctx: &Context,
    repr: &Representation,
) -> ValidateResult {
    match value {
        Value::Text(text) if ai_matches_length(ai, text.len()) => Ok(()),
        Value::Text(_) => Err(ctx.mismatch(format!("{}", repr))),
        _ => Err(ctx.mismatch(format!("{}", repr))),
    }
}

fn validate_repr_array(
    ai: Option<u64>,
    value: &Value,
    ctx: &Context,
    repr: &Representation,
) -> ValidateResult {
    match value {
        Value::Array(values) if ai_matches_length(ai, values.len()) => Ok(()),
        Value::Array(_) => Err(ctx.mismatch(format!("{}", repr))),
        _ => Err(ctx.mismatch(format!("{}", repr))),
    }
}

fn validate_repr_map(
    ai: Option<u64>,
    value: &Value,
    ctx: &Context,
    repr: &Representation,
) -> ValidateResult {
    match value {
        Value::Map(values) if ai_matches_length(ai, values.len()) => Ok(()),
        Value::Map(_) => Err(ctx.mismatch(format!("{}", repr))),
        _ => Err(ctx.mismatch(format!("{}", repr))),
    }
}

fn validate_repr_tag(
    ai: Option<u64>,
    value: &Value,
    ctx: &Context,
    repr: &Representation,
) -> ValidateResult {
    match (ai, value) {
        (None, Value::Tagged(_, _)) => Ok(()),
        (Some(tag), Value::Tagged(actual, _)) if tag == *actual => Ok(()),
        (_, _) => Err(ctx.mismatch(format!("{}", repr))),
    }
}

fn validate_repr_simple(
    ai: Option<u64>,
    value: &Value,
    ctx: &Context,
    repr: &Representation,
) -> ValidateResult {
    let ok = match (ai, value) {
        (
            None,
            Value::Bool(_) | Value::Null | Value::Undefined | Value::Simple(_) | Value::Float(_),
        ) => true,
        (Some(20), Value::Bool(false)) => true,
        (Some(21), Value::Bool(true)) => true,
        (Some(22), Value::Null) => true,
        (Some(23), Value::Undefined) => true,
        (Some(24), Value::Simple(simple)) => *simple >= 24,
        (Some(0..=19), Value::Simple(simple)) => u64::from(*simple) == ai.unwrap(),
        (Some(25), Value::Float(float)) => is_f16_representable(float.0),
        (Some(26), Value::Float(float)) => is_f32_representable(float.0),
        (Some(27), Value::Float(_)) => true,
        _ => false,
    };

    if ok {
        Ok(())
    } else {
        Err(ctx.mismatch(format!("{}", repr)))
    }
}

fn ai_matches_unsigned(ai: Option<u64>, value: u128) -> bool {
    match ai {
        None => true,
        Some(ai @ 0..=23) => value == ai as u128,
        Some(24) => (24..=u8::MAX as u128).contains(&value),
        Some(25) => ((u8::MAX as u128 + 1)..=u16::MAX as u128).contains(&value),
        Some(26) => ((u16::MAX as u128 + 1)..=u32::MAX as u128).contains(&value),
        Some(27) => ((u32::MAX as u128 + 1)..=u64::MAX as u128).contains(&value),
        Some(_) => false,
    }
}

fn ai_matches_length(ai: Option<u64>, len: usize) -> bool {
    match ai {
        None => true,
        Some(31) => true,
        Some(ai) => ai_matches_unsigned(Some(ai), len as u128),
    }
}

fn is_f32_representable(value: f64) -> bool {
    // The cast-and-compare idiom is the standard way to test representability:
    // if the round-trip through f32 is lossless, the value fits exactly.
    #[allow(clippy::cast_possible_truncation)]
    let as_f32 = value as f32;
    value.is_nan() || (f64::from(as_f32) == value)
}

fn is_f16_representable(value: f64) -> bool {
    if value.is_nan() {
        return true;
    }
    if !is_f32_representable(value) {
        return false;
    }
    #[allow(clippy::cast_possible_truncation)]
    let value = value as f32;
    f16_to_f32(f32_to_f16_bits(value)) == value
}

fn f32_to_f16_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x7fffff;

    if exp == 0xff {
        if mant == 0 {
            return sign | 0x7c00;
        }
        return sign | 0x7e00;
    }

    let exp16 = exp - 127 + 15;
    if exp16 >= 0x1f {
        return sign | 0x7c00;
    }
    if exp16 <= 0 {
        if exp16 < -10 {
            return sign;
        }
        let mantissa = mant | 0x800000;
        let shift = 14 - exp16;
        // `mantissa` has at most 24 significant bits; for shift in 14..=24 the
        // result fits in 11 bits.
        #[allow(clippy::cast_possible_truncation)]
        let mut half = (mantissa >> shift) as u16;
        if ((mantissa >> (shift - 1)) & 1) != 0 {
            half += 1;
        }
        return sign | half;
    }

    // exp16 is in 1..=30 here (caught by the earlier `>= 0x1f` branch),
    // and `mant >> 13` keeps 10 bits — both fit in u16.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let mut half = sign | ((exp16 as u16) << 10) | ((mant >> 13) as u16);
    if ((mant >> 12) & 1) != 0 {
        half += 1;
    }
    half
}

fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits & 0x8000) as u32) << 16;
    let exp = ((bits >> 10) & 0x1f) as u32;
    let mant = (bits & 0x03ff) as u32;

    let out = match (exp, mant) {
        (0, 0) => sign,
        (0, mant) => {
            let mut mant = mant;
            let mut exp = -14i32;
            while (mant & 0x0400) == 0 {
                mant <<= 1;
                exp -= 1;
            }
            mant &= 0x03ff;
            sign | (((exp + 127) as u32) << 23) | (mant << 13)
        }
        (0x1f, 0) => sign | 0x7f80_0000,
        (0x1f, mant) => sign | 0x7f80_0000 | (mant << 13),
        (exp, mant) => sign | ((exp + 112) << 23) | (mant << 13),
    };

    f32::from_bits(out)
}

// Find a specific key in the map and return that key plus a reference to its value.
fn map_search_literal<'a>(
    literal: &Literal,
    working_map: &'a mut WorkingMap,
    ctx: &Context,
) -> TempResult<(Value, &'a Value)> {
    let search_key = Value::from(literal);
    match working_map.peek_at(&search_key) {
        Some(val) => Ok((search_key, val)),
        None => {
            // We didn't find the key; return an error
            Err(ctx
                .at_map_key(&search_key)
                .mismatch(format!("map{{{}}}", literal)))
        }
    }
}

// Iterate over each key in the working map, looking for a match.
// If we find a match, return a copy of the key, and a reference to the value.
// This is less efficient than map_search_literal.
fn map_search<'a>(
    node: &Node,
    working_map: &'a mut WorkingMap,
    ctx: &Context,
) -> TempResult<(Value, &'a Value)> {
    for (key, value) in &working_map.map {
        let attempt = validate(key, node, ctx);
        if attempt.is_ok() {
            return Ok((key.clone(), value));
        }
    }
    // We searched all the keys without finding a match.  Validation fails.
    if let Some(key) = expected_map_key(ctx, node) {
        Err(ctx.at_map_key(&key).mismatch(format!("map{{{}}}", node)))
    } else {
        Err(ctx.mismatch(format!("map{{{}}}", node)))
    }
}

// Note `ty` is passed by value because clippy says it's only 1 byte.
fn validate_prelude_type(ty: PreludeType, value: &Value, ctx: &Context) -> ValidateResult {
    match (ty, value) {
        (PreludeType::Any, _) => Ok(()),
        (PreludeType::Nil, Value::Null) => Ok(()),
        (PreludeType::Nil, _) => Err(ctx.mismatch("nil")),
        (PreludeType::Undefined, Value::Undefined) => Ok(()),
        (PreludeType::Undefined, _) => Err(ctx.mismatch("undefined")),
        (PreludeType::Bool, Value::Bool(_)) => Ok(()),
        (PreludeType::Bool, _) => Err(ctx.mismatch("bool")),
        (PreludeType::Int, Value::Integer(_)) => Ok(()),
        (PreludeType::Int, _) => Err(ctx.mismatch("int")),
        (PreludeType::Uint, Value::Integer(x)) if *x >= 0 => Ok(()),
        (PreludeType::Uint, _) => Err(ctx.mismatch("uint")),
        (PreludeType::Nint, Value::Integer(x)) if *x < 0 => Ok(()),
        (PreludeType::Nint, _) => Err(ctx.mismatch("nint")),
        (PreludeType::Float, Value::Float(_)) => Ok(()),
        (PreludeType::Float, _) => Err(ctx.mismatch("float")),
        (PreludeType::Tstr, Value::Text(_)) => Ok(()),
        (PreludeType::Tstr, _) => Err(ctx.mismatch("tstr")),
        (PreludeType::Bstr, Value::Bytes(_)) => Ok(()),
        (PreludeType::Bstr, _) => Err(ctx.mismatch("bstr")),
    }
}

#[derive(Copy, Clone)]
enum NumericTargetKind {
    Uint,
    Nint,
    Int,
    Float,
}

fn numeric_target_kind(node: &Node) -> Option<NumericTargetKind> {
    match node {
        Node::PreludeType(PreludeType::Uint) => Some(NumericTargetKind::Uint),
        Node::PreludeType(PreludeType::Nint) => Some(NumericTargetKind::Nint),
        Node::PreludeType(PreludeType::Int) => Some(NumericTargetKind::Int),
        Node::PreludeType(PreludeType::Float) => Some(NumericTargetKind::Float),
        Node::Representation(Representation { major: Some(0), .. }) => {
            Some(NumericTargetKind::Uint)
        }
        Node::Representation(Representation { major: Some(1), .. }) => {
            Some(NumericTargetKind::Nint)
        }
        Node::Representation(Representation {
            major: Some(7),
            ai: Some(25..=27),
        }) => Some(NumericTargetKind::Float),
        Node::Choice(choice) => {
            let mut saw_uint = false;
            let mut saw_nint = false;
            let mut saw_float = false;

            for option in &choice.options {
                match numeric_target_kind(option)? {
                    NumericTargetKind::Uint => saw_uint = true,
                    NumericTargetKind::Nint => saw_nint = true,
                    NumericTargetKind::Int => {
                        saw_uint = true;
                        saw_nint = true;
                    }
                    NumericTargetKind::Float => saw_float = true,
                }
            }

            match (saw_uint, saw_nint, saw_float) {
                (false, false, true) => Some(NumericTargetKind::Float),
                (true, false, false) => Some(NumericTargetKind::Uint),
                (false, true, false) => Some(NumericTargetKind::Nint),
                (true, true, false) => Some(NumericTargetKind::Int),
                _ => None,
            }
        }
        _ => None,
    }
}

// FIXME: should this be combined with Map handling?
fn validate_array(ar: &Array, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Array(a) => validate_array_part2(ar, a, ctx),
        _ => Err(ctx.mismatch("array")),
    }
}

fn validate_array_part2(ar: &Array, value_array: &[Value], ctx: &Context) -> ValidateResult {
    // Strategy for validating an array:
    // 1. We assume that the code that constructed the IVT Array placed the
    //    members in matching order (literals first, more general types at the
    //    end) so that we consume IVT Array members in order without worrying
    //    about non-deterministic results.
    // 2. Make a mutable working copy of the Value::Array contents
    // 3. Iterate over the IVT Array, searching the working copy for a
    //    matching key.
    // 4. If a match is found, remove the value from our working copy.
    // 6. If the IVT member can consume multiple values, repeat the search for
    //    this key.
    // 7. If a match is not found and the member is optional (or we've already
    //    consumed an acceptable number of keys), continue to the next IVT
    //    member.
    // 8. If the member is not found and we haven't consumed the expected
    //    number of values, return an error.

    let mut working_array = WorkingArray::new(value_array);

    for member in &ar.members {
        validate_array_member(member, &mut working_array, ctx)?;
    }
    if working_array.array.is_empty() {
        Ok(())
    } else {
        // If the working map isn't empty, that means we had some extra values
        // that didn't match anything.
        // FIXME: Should this be a unique error type?
        Err(ctx
            .at_array_index(working_array.current_index())
            .mismatch("shorter array"))
    }
}

fn validate_array_member(
    member: &Node,
    working_array: &mut WorkingArray,
    ctx: &Context,
) -> ValidateResult {
    match member {
        // FIXME: does it make sense for this to destructure & dispatch
        // each Node type here?  Is there any way to make this generic?
        Node::Occur(o) => validate_array_occur(o, working_array, ctx),
        Node::KeyValue(kv) => {
            // The key is ignored.  Validate the value only.
            // FIXME: should we try to use the key to provide a more
            // useful error message?
            validate_array_value(&kv.value, working_array, ctx)
        }
        Node::Rule(r) => {
            // FIXME: This seems like a gross hack.  We need to dereference
            // the rule here, because if we drop to the bottom and call
            // validate_array_value() then we lose our ability to "see
            // through" KeyValue and Group nodes while remembering that we are
            // in an array context (with a particular working copy).
            // BUG: Choice nodes will have the same problem.

            let answer = ctx.lookup_rule(r)?;
            validate_array_member(answer.node, working_array, &answer.ctx)
        }
        Node::Unwrap(r) => {
            // Like Rule, we are dereferencing the Rule by hand here so that
            // we can "see through" to the underlying data without forgetting
            // we were in an array context.
            let answer = ctx.lookup_rule(r)?;
            validate_array_unwrap(answer.node, working_array, &answer.ctx)
        }
        Node::Choice(c) => {
            // We need to explore each of the possible choices.
            // We can't use validate_array_value() because we'll lose our
            // array context.
            for option in &c.options {
                match validate_array_member(option, working_array, ctx) {
                    Ok(()) => {
                        return Ok(());
                    }
                    Err(e) => {
                        // Only fail if the error is considered fatal.
                        // Otherwise, we'll keep trying other options.
                        if e.is_fatal() {
                            return Err(e);
                        }
                    }
                }
            }
            // None of the choices worked.
            let expected = format!("choice of {}", c.options.len());
            Err(ctx.mismatch(expected))
        }
        Node::Group(g) => {
            // As we call validate_array_member, we don't know how many items
            // it might speculatively pop from the list.  So we'll take a snapshot
            // now and commit our changes if we match successfully (and roll them
            // back if it fails).
            working_array.snapshot();

            // Recurse into each member of the group.
            for group_member in &g.members {
                match validate_array_member(group_member, working_array, ctx) {
                    Ok(_) => {
                        // So far so good...
                    }
                    Err(e) => {
                        // Since we failed to validate the entire group, rewind to our most
                        // recent snapshot.  This may put values back into the array,
                        // so they can be matched by whatever we try next (or trigger
                        // an error if they aren't consumed by anything).
                        working_array.rewind();
                        return Err(e);
                    }
                }
            }
            // All group members validated Ok.
            working_array.commit();
            Ok(())
        }
        m => validate_array_value(m, working_array, ctx),
    }
}

fn validate_array_unwrap(
    node: &Node,
    working_array: &mut WorkingArray,
    ctx: &Context,
) -> ValidateResult {
    // After traversing an unwrap from inside an array, the next node must be an
    // Array node too.
    match node {
        Node::Array(a) => {
            // Recurse into each member of the unwrapped array.
            for member in &a.members {
                validate_array_member(member, working_array, ctx)?;
            }
            // All array members validated Ok.
            Ok(())
        }
        _ => Err(ctx.mismatch("unwrap array")),
    }
}

/// Validate an occurrence against a mutable working array.
// FIXME: this is pretty similar to validate_map_occur; maybe they can be combined?
fn validate_array_occur(
    occur: &Occur,
    working_array: &mut WorkingArray,
    ctx: &Context,
) -> ValidateResult {
    let (lower_limit, upper_limit) = occur.limits();
    let mut count: usize = 0;

    loop {
        match validate_array_member(&occur.node, working_array, ctx) {
            Ok(_) => (),
            Err(e) => {
                if e.is_mismatch() {
                    // Stop trying to match this occurrence.
                    break;
                }
                // The error is something serious (e.g. MissingRule or
                // Unsupported).  We should fail now and propagate that
                // error upward.
                return Err(e);
            }
        }
        count += 1;
        if count >= upper_limit {
            // Stop matching; we've consumed the maximum number of this key.
            break;
        }
    }
    if count < lower_limit {
        return Err(ctx.mismatch(format!("more array element [{}]", occur)));
    }
    Ok(())
}

/// Validate some node against a mutable working array.
fn validate_array_value(
    node: &Node,
    working_array: &mut WorkingArray,
    ctx: &Context,
) -> ValidateResult {
    let current_index = working_array.current_index();
    match working_array.peek_front() {
        Some(val) => {
            let value_ctx = ctx.at_array_index(current_index);
            validate(val, node, &value_ctx)?;
            // We had a successful match; remove the matched value.
            working_array.pop_front();
            Ok(())
        }
        None => Err(ctx
            .at_array_index(current_index)
            .mismatch(format!("array element {}", node))),
    }
}

fn validate_map(m: &Map, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Map(vm) => validate_map_part2(m, vm, ctx),
        _ => Err(ctx.mismatch("map")),
    }
}

fn validate_map_part2(m: &Map, value_map: &ValueMap, ctx: &Context) -> ValidateResult {
    // Strategy for validating a map:
    // 1. We assume that the code that constructed the IVT Map placed the keys
    //    in matching order (literals first, more general types at the end) so
    //    that we consume IVT Map keys in order without worrying about non-
    //    deterministic results.
    // 2. Make a mutable working copy of the Value::Map contents
    // 3. Iterate over the IVT Map, searching the Value::Map for a matching key.
    // 4. If a match is found, remove the key-value pair from our working copy.
    // 5. Validate the key's corresponding value.
    // 6. If the key can consume multiple values, repeat the search for this key.
    // 7. If the key is not found and the key is optional (or we've already consumed
    //    an acceptable number of keys), continue to the next key.
    // 8. If the key is not found and we haven't consumed the expected number of
    //    keys, return an error.

    let mut working_map = WorkingMap::new(value_map);

    for member in &m.members {
        validate_map_member(member, &mut working_map, ctx).map_err(|e| {
            // If a MapCut error pops out here, change it to a Mismatch, so that
            // it can't cause trouble in nested maps.
            e.erase_mapcut()
        })?;
    }
    if working_map.map.is_empty() {
        Ok(())
    } else {
        // If the working map isn't empty, that means we had some extra values
        // that didn't match anything.
        let extra_key = working_map.map.keys().next().unwrap();
        Err(ctx.at_map_key(extra_key).mismatch("shorter map"))
    }
}

fn validate_map_member(
    member: &Node,
    working_map: &mut WorkingMap,
    ctx: &Context,
) -> ValidateResult {
    match member {
        // FIXME: does it make sense for this to destructure & dispatch
        // each Node type here?  Is there any way to make this generic?
        Node::Occur(o) => validate_map_occur(o, working_map, ctx),
        Node::KeyValue(kv) => validate_map_keyvalue(kv, working_map, ctx),
        Node::Rule(r) => {
            // We can't use the generic validate() here; we would forget that
            // we were in a map context.  We need to punch down a level into
            // the rule and match again.
            let answer = ctx.lookup_rule(r)?;
            validate_map_member(answer.node, working_map, &answer.ctx)
        }
        Node::Unwrap(r) => {
            // Like Rule, we are dereferencing the Rule by hand here so that
            // we can "see through" to the underlying data without forgetting
            // we were in a map context.
            let answer = ctx.lookup_rule(r)?;
            validate_map_unwrap(answer.node, working_map, &answer.ctx)
        }
        Node::Group(g) => {
            // As we call validate_array_member, we don't know how many items
            // it might speculatively pop from the list.  So we'll take a
            // snapshot now and commit our changes if we match successfully
            // (and roll them back if it fails).
            working_map.snapshot();

            // Recurse into each member of the group.
            for group_member in &g.members {
                match validate_map_member(group_member, working_map, ctx) {
                    Ok(_) => {
                        // So far so good...
                    }
                    Err(e) => {
                        // Since we failed to validate the entire group,
                        // rewind to our most recent snapshot.  This may put
                        // values back into the map, so they can be matched by
                        // whatever we try next (or trigger an error if they
                        // aren't consumed by anything).
                        working_map.rewind();

                        // Also forget any MapCut errors, so that a sibling
                        // group may succeed where we failed.
                        return Err(e.erase_mapcut());
                    }
                }
            }
            // All group members validated Ok.
            working_map.commit();
            Ok(())
        }
        Node::Choice(c) => validate_map_choice(&c.options, working_map, ctx),
        Node::Choiceify(r) => validate_map_choiceify(r, working_map, ctx),
        Node::ChoiceifyInline(a) => validate_map_choiceify_members(&a.members, working_map, ctx),

        // I don't think any of these are possible using CDDL grammar.
        Node::Literal(_) => Err(ValidateError::Structural("literal map member".into())),
        Node::PreludeType(_) => Err(ValidateError::Structural("prelude type map member".into())),
        Node::Representation(_) => Err(ValidateError::Structural(
            "representation map member".into(),
        )),
        Node::Map(_) => Err(ValidateError::Structural("map as map member".into())),
        Node::Array(_) => Err(ValidateError::Structural("array as map member".into())),
        Node::Tagged(_) => Err(ValidateError::Structural("tagged map member".into())),
        Node::Range(_) => Err(ValidateError::Structural("range as map member".into())),
        Node::Control(_) => Err(ValidateError::Structural("control op as map member".into())),
    }
}

fn validate_map_choice(
    options: &[Node],
    working_map: &mut WorkingMap,
    ctx: &Context,
) -> ValidateResult {
    // We need to explore each of the possible choices.
    for option in options {
        match validate_map_member(option, working_map, ctx) {
            Ok(()) => {
                return Ok(());
            }
            Err(e) => {
                // We can keep trying other options as long as the
                // error is a Mismatch, not a MapCut or something
                // fatal.
                if !e.is_mismatch() {
                    return Err(e);
                }
            }
        }
    }
    // None of the choices worked.
    let expected = format!("choice of {}", options.len());
    Err(ctx.mismatch(expected))
}

// TODO: this duplicates a lot of code from validate_choiceify_members. Merge them?
fn validate_map_choiceify_members(
    choices: &[Node],
    working_map: &mut WorkingMap,
    ctx: &Context,
) -> ValidateResult {
    // Iterate over the input nodes. We expect a list of KeyValue variants.
    // For each KeyValue, extract its .value member and try to validate that.
    // Because we are in a group context, referring to other groups by name is
    // also allowed; we will transparently unwrap those (recursively).

    for item in choices {
        let validate_result = match item {
            Node::KeyValue(kv) => {
                // Even though we're in a map, the choicify operation
                // usually throws away the keys on its immediate operand.
                // If that leaves us with something that makes no sense as a
                // map member, fall back to validating the full KeyValue.
                match validate_map_member(&kv.value, working_map, ctx) {
                    Err(ValidateError::Structural(_)) => {
                        validate_map_member(item, working_map, ctx)
                    }
                    other => other,
                }
            }
            Node::Rule(rule) => {
                // In map context, the value of a choiceified group member may
                // itself be a named group. Treat that referenced group as the
                // choice item rather than recursively choiceifying it.
                let NodeContext { node, ctx } = ctx.lookup_rule(rule)?;
                validate_map_member(node, working_map, &ctx)
            }
            _ => {
                // The flatten code will simplify a key-less KeyValue
                // to just a plain Node; handle that here.
                validate_map_member(item, working_map, ctx)
            }
        };

        // This part is the same as validate_map_choice().
        // If we matched, return Ok immediately.
        // If we didn't, keep searching (unless the error is not a mismatch).
        match validate_result {
            Ok(()) => {
                return Ok(());
            }
            Err(e) => {
                // We can keep trying other options as long as the
                // error is a Mismatch, not a MapCut or something
                // fatal.
                if !e.is_mismatch() {
                    return Err(e);
                }
            }
        }
    }
    let expected = format!("choiceified group of {}", choices.len());
    Err(ctx.mismatch(expected))
}

/// Validate a "choice-ified group" (the CDDL "&" operator)
///
/// Each value in the named group will be used as a possible choice.
fn validate_map_choiceify(
    rule: &Rule,
    working_map: &mut WorkingMap,
    ctx: &Context,
) -> ValidateResult {
    let NodeContext { node, ctx } = ctx.lookup_rule(rule)?;
    match node {
        Node::Group(g) => validate_map_choiceify_members(&g.members, working_map, &ctx),
        Node::Rule(r) => validate_map_choiceify(r, working_map, &ctx),
        _ => Err(ValidateError::Structural(
            "improper map choiceify target".into(),
        )),
    }
}

fn validate_map_unwrap(node: &Node, working_map: &mut WorkingMap, ctx: &Context) -> ValidateResult {
    // After traversing an unwrap from inside a map, the next node must be a
    // Map node too.
    match node {
        Node::Map(m) => {
            // Recurse into each member of the unwrapped array.
            for member in &m.members {
                validate_map_member(member, working_map, ctx)?;
            }
            // All array members validated Ok.
            Ok(())
        }
        _ => Err(ctx.mismatch("unwrap map")),
    }
}

/// Validate an occurrence against a mutable working map.
fn validate_map_occur(
    occur: &Occur,
    working_map: &mut WorkingMap,
    ctx: &Context,
) -> ValidateResult {
    let (lower_limit, upper_limit) = occur.limits();
    let mut count: usize = 0;

    loop {
        match validate_map_member(&occur.node, working_map, ctx) {
            Ok(_) => (),
            Err(e) => {
                if e.is_mismatch() {
                    // Stop trying to match this occurrence.
                    break;
                }
                // Either we got a MapCut error, or it's something even more
                // serious (e.g. MissingRule or Unsupported).  We should fail
                // now and propagate that error upward.
                return Err(e);
            }
        }
        count += 1;
        if count >= upper_limit {
            // Stop matching; we've consumed the maximum number of this key.
            break;
        }
    }
    if count < lower_limit {
        // Read this format string as "{{" then "{}" then "}}"
        // The first and last print a single brace; the value is in the
        // middle, e.g "{foo}".
        let expected = format!("map{{{}}}]", occur);
        return if let Some(key) = expected_map_key(ctx, &occur.node) {
            Err(ctx.at_map_key(&key).mismatch(expected))
        } else {
            Err(ctx.mismatch(expected))
        };
    }
    Ok(())
}

/// Validate a key-value pair against a mutable working map.
fn validate_map_keyvalue(
    kv: &KeyValue,
    working_map: &mut WorkingMap,
    ctx: &Context,
) -> ValidateResult {
    // CDDL syntax reminder:
    //   a => b   ; non-cut
    //   a ^ => b ; cut
    //   a: b     ; cut
    //
    // If we're using "cut" semantics, a partial match (key matches + value
    // mismatch) should force validation failure for the entire map.  We
    // signal this to our caller with a MapCut error.
    // If we're using "non-cut" semantics, a partial match will leave the
    // key-value pair in place, in the hope it may match something else.

    let key_node = &kv.key;
    let val_node = &kv.value;
    let cut = kv.cut;

    // If we fail to validate a key, exit now with an error.
    let (working_key, working_val) = validate_map_key(working_map, key_node, ctx).map_err(|e| {
        match expected_map_key(ctx, key_node) {
            Some(key) => match ctx.at_map_key(&key).path() {
                Some(path) => e.with_location_if_missing(path),
                None => e,
            },
            None => e,
        }
    })?;

    // Match the value that was returned.
    let value_ctx = ctx.at_map_key(&working_key);
    match validate(working_val, val_node, &value_ctx) {
        Ok(()) => {
            working_map.remove(&working_key);
            Ok(())
        }
        Err(e) => {
            match (cut, e) {
                (true, ValidateError::Mismatch(m)) => {
                    // If "cut" semantics are in force, then rewrite Mismatch errors.
                    // This allows special handling when nested inside Occur nodes.
                    Err(ValidateError::MapCut(m))
                }
                (_, x) => Err(x),
            }
        }
    }
}

fn validate_standalone_group(g: &Group, value: &Value, ctx: &Context) -> ValidateResult {
    // Since we're not in an array or map context, it's not clear how we should
    // validate a group containing multiple elements.  If we see one, return an
    // error.
    match g.members.len() {
        1 => {
            // Since our group has length 1, validate against that single element.
            validate(value, &g.members[0], ctx)
        }
        _ => Err(ValidateError::Unsupported("standalone group".into())),
    }
}

fn deref_range_rule(node: &Node, ctx: &Context) -> TempResult<Literal> {
    match node {
        Node::Literal(l) => Ok(l.clone()),
        Node::Rule(r) => {
            let answer = ctx.lookup_rule(r)?;
            deref_range_rule(answer.node, &answer.ctx)
        }
        _ => Err(ValidateError::Structural(
            "confusing type on range operator".into(),
        )),
    }
}

// Returns true if value is within range
fn check_range<T: PartialOrd>(start: T, end: T, value: T, inclusive: bool) -> bool {
    if value < start {
        return false;
    }
    if inclusive {
        value <= end
    } else {
        value < end
    }
}

fn validate_range(range: &Range, value: &Value, ctx: &Context) -> ValidateResult {
    // first dereference rules on start and end, if necessary.
    let start = deref_range_rule(&range.start, ctx)?;
    let end = deref_range_rule(&range.end, ctx)?;

    match (&start, &end, &value) {
        (Literal::Int(i1), Literal::Int(i2), Value::Integer(v)) => {
            if check_range(i1, i2, v, range.inclusive) {
                Ok(())
            } else {
                Err(ctx.mismatch(format!("{}", range)))
            }
        }
        (Literal::Float(f1), Literal::Float(f2), Value::Float(v)) => {
            if check_range(f1, f2, &v.0, range.inclusive) {
                Ok(())
            } else {
                Err(ctx.mismatch(format!("{}", range)))
            }
        }
        _ => {
            if discriminant(&start) == discriminant(&end) {
                // The range types were the same, so this is just a mismatch.
                Err(ctx.mismatch(format!("{}", range)))
            } else {
                // The range types didn't agree; return an error that points the
                // finger at the CDDL instead.
                Err(ValidateError::Structural(
                    "mismatched types on range operator".into(),
                ))
            }
        }
    }
}

// Follow a chain of Rule references until we reach a non-Rule node.
fn chase_rules<'a, F, R>(node: &'a Node, ctx: &'a Context<'a>, f: F) -> TempResult<R>
where
    F: Fn(&Node) -> TempResult<R>,
    R: 'static,
{
    if let Node::Rule(rule) = node {
        let answer = ctx.lookup_rule(rule)?;
        chase_rules(answer.node, &answer.ctx, f)
    } else {
        f(node)
    }
}

fn validate_control(ctl: &Control, value: &Value, ctx: &Context) -> ValidateResult {
    match ctl {
        Control::Size(ctl_size) => validate_control_size(ctl_size, value, ctx),
        Control::Bits(ctl_bits) => validate_control_bits(ctl_bits, value, ctx),
        Control::Lt(ctl_lt) => validate_control_lt(ctl_lt, value, ctx),
        Control::Le(ctl_le) => validate_control_le(ctl_le, value, ctx),
        Control::Gt(ctl_gt) => validate_control_gt(ctl_gt, value, ctx),
        Control::Ge(ctl_ge) => validate_control_ge(ctl_ge, value, ctx),
        Control::Regexp(re) => validate_control_regexp(re, value, ctx),
        Control::Cbor(ctl_cbor) => validate_control_cbor(ctl_cbor, value, ctx),
        Control::CborSeq(ctl_cborseq) => validate_control_cborseq(ctl_cborseq, value, ctx),
        Control::And(ctl_and) => validate_control_and(ctl_and, value, ctx),
        Control::Within(ctl_within) => validate_control_within(ctl_within, value, ctx),
        Control::Eq(ctl_eq) => validate_control_eq(ctl_eq, value, ctx),
        Control::Ne(ctl_ne) => validate_control_ne(ctl_ne, value, ctx),
        Control::Default(ctl_default) => validate_control_default(ctl_default, value, ctx),
    }
}

#[cfg(not(feature = "ciborium"))]
fn validate_control_cbor(_ctl_cbor: &CtlOpCbor, _value: &Value, _ctx: &Context) -> ValidateResult {
    Err(ValidateError::Unsupported(
        "'.cbor' control operator; enable ciborium feature to support.".into(),
    ))
}

#[cfg(not(feature = "ciborium"))]
fn validate_control_cborseq(
    _ctl_cborseq: &CtlOpCborSeq,
    _value: &Value,
    _ctx: &Context,
) -> ValidateResult {
    Err(ValidateError::Unsupported(
        "'.cborseq' control operator; enable ciborium feature to support.".into(),
    ))
}

#[cfg(feature = "ciborium")]
fn validate_control_cbor(ctl_cbor: &CtlOpCbor, value: &Value, ctx: &Context) -> ValidateResult {
    use ciborium::Value as CBOR_Value;
    use std::convert::TryFrom;

    match value {
        Value::Bytes(bytes) => {
            let cbor_value: CBOR_Value = ciborium::from_reader(bytes.as_slice())
                .map_err(|e| ValidateError::ValueError(format!("{}", e)))?;

            let nested_value = Value::try_from(cbor_value)?;

            let nested_ctx = ctx.in_embedded_cbor();
            validate(&nested_value, ctl_cbor.node.as_ref(), &nested_ctx)
        }
        _ => Err::<(), ValidateError>(ctx.mismatch("Bytes")),
    }
}

#[cfg(feature = "ciborium")]
fn validate_control_cborseq(
    ctl_cborseq: &CtlOpCborSeq,
    value: &Value,
    ctx: &Context,
) -> ValidateResult {
    use crate::cbor_index::parse_cbor_sequence;

    match value {
        Value::Bytes(bytes) => {
            let nested_value = Value::Array(parse_cbor_sequence(bytes)?);
            let nested_ctx = ctx.in_embedded_cbor();
            validate(&nested_value, ctl_cborseq.node.as_ref(), &nested_ctx)
        }
        _ => Err::<(), ValidateError>(ctx.mismatch("Bytes")),
    }
}

fn validate_control_and(ctl: &CtlOpAnd, value: &Value, ctx: &Context) -> ValidateResult {
    validate(value, ctl.target.as_ref(), ctx)?;
    validate(value, ctl.and.as_ref(), ctx)
}

fn validate_control_within(ctl: &CtlOpWithin, value: &Value, ctx: &Context) -> ValidateResult {
    validate(value, ctl.target.as_ref(), ctx)?;
    validate(value, ctl.within.as_ref(), ctx)
}

fn validate_control_eq(ctl: &CtlOpEq, value: &Value, ctx: &Context) -> ValidateResult {
    validate(value, ctl.target.as_ref(), ctx)?;
    validate(value, ctl.value.as_ref(), ctx)
}

fn validate_control_ne(ctl: &CtlOpNe, value: &Value, ctx: &Context) -> ValidateResult {
    validate(value, ctl.target.as_ref(), ctx)?;
    match validate(value, ctl.value.as_ref(), ctx) {
        Ok(()) => Err(ctx.mismatch("value not allowed by .ne")),
        Err(e) if e.is_mismatch() => Ok(()),
        Err(e) => Err(e),
    }
}

fn validate_control_default(ctl: &CtlOpDefault, value: &Value, ctx: &Context) -> ValidateResult {
    validate(value, ctl.target.as_ref(), ctx)?;
    match validate(value, ctl.value.as_ref(), ctx) {
        Ok(()) => Err(ctx.mismatch("value not allowed by .default")),
        Err(e) if e.is_mismatch() => Ok(()),
        Err(e) => Err(e),
    }
}

fn validate_control_bits(ctl: &CtlOpBits, value: &Value, ctx: &Context) -> ValidateResult {
    chase_rules(&ctl.target, ctx, |target_node| match target_node {
        Node::PreludeType(PreludeType::Bstr)
        | Node::Representation(Representation {
            major: Some(2),
            ai: None,
        }) => validate_bits_bstr(ctl.bits.as_ref(), value, ctx),
        Node::PreludeType(PreludeType::Uint)
        | Node::Representation(Representation {
            major: Some(0),
            ai: None,
        }) => validate_bits_uint(ctl.bits.as_ref(), value, ctx),
        _ => Err(ValidateError::Structural(format!(
            "bad .bits target type ({})",
            target_node
        ))),
    })
}

fn validate_bits_allowed(bits: &Node, bit_number: usize, ctx: &Context) -> ValidateResult {
    let bit_value = Value::Integer(bit_number as i128);
    validate(&bit_value, bits, ctx)
}

fn validate_bits_bstr(bits: &Node, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Bytes(bytes) => {
            for (byte_index, byte) in bytes.iter().enumerate() {
                for bit_in_byte in 0..8u8 {
                    if byte & (1 << bit_in_byte) != 0 {
                        let bit_number = byte_index * 8 + bit_in_byte as usize;
                        validate_bits_allowed(bits, bit_number, ctx)
                            .map_err(|_| ctx.mismatch("bstr bits outside .bits mask"))?;
                    }
                }
            }
            Ok(())
        }
        _ => Err(ctx.mismatch("bstr")),
    }
}

fn validate_bits_uint(bits: &Node, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Integer(integer) if *integer >= 0 => {
            let mut value = *integer as u128;
            let mut bit_number = 0usize;
            while value != 0 {
                if value & 1 != 0 {
                    validate_bits_allowed(bits, bit_number, ctx)
                        .map_err(|_| ctx.mismatch("uint bits outside .bits mask"))?;
                }
                value >>= 1;
                bit_number += 1;
            }
            Ok(())
        }
        _ => Err(ctx.mismatch("uint")),
    }
}

fn validate_control_size(ctl: &CtlOpSize, value: &Value, ctx: &Context) -> ValidateResult {
    let size: Range = chase_rules(&ctl.size, ctx, normalize_size_range)?;

    chase_rules(&ctl.target, ctx, |target_node| {
        // Ensure that the target node evaluates to some type that is
        // compatible with the .size operator, and then validate the size limit.
        match target_node {
            Node::PreludeType(PreludeType::Uint)
            | Node::Representation(Representation {
                major: Some(0),
                ai: None,
            }) => validate_size_uint(&size, value, ctx),
            Node::PreludeType(PreludeType::Tstr)
            | Node::Representation(Representation {
                major: Some(3),
                ai: None,
            }) => validate_size_tstr(&size, value, ctx),
            Node::PreludeType(PreludeType::Bstr)
            | Node::Representation(Representation {
                major: Some(2),
                ai: None,
            }) => validate_size_bstr(&size, value, ctx),
            _ => {
                let msg = format!("bad .size target type ({})", target_node);

                Err(ValidateError::Structural(msg))
            }
        }
    })
}

fn validate_control_lt(ctl: &CtlOpLt, value: &Value, ctx: &Context) -> ValidateResult {
    // Resolve the limit to an integer literal (rules are allowed).
    let lt: i128 = chase_rules(&ctl.lt, ctx, |lt_node| match lt_node {
        Node::Literal(Literal::Int(i)) => Ok(*i),
        _ => {
            let msg = format!("bad .lt argument type ({})", lt_node);
            Err(ValidateError::Structural(msg))
        }
    })?;

    chase_rules(&ctl.target, ctx, |target_node| {
        validate(value, target_node, ctx)?;
        // Ensure the target type is compatible with `.lt`, then validate.
        match numeric_target_kind(target_node) {
            Some(NumericTargetKind::Uint) => validate_lt_uint(lt, value, ctx),
            Some(NumericTargetKind::Nint) => validate_lt_nint(lt, value, ctx),
            Some(NumericTargetKind::Int) => validate_lt_int(lt, value, ctx),
            Some(NumericTargetKind::Float) => Err(ValidateError::Structural(
                ".lt for float is not supported yet".into(),
            )),
            None => {
                let msg = format!("bad .lt target type ({})", target_node);
                Err(ValidateError::Structural(msg))
            }
        }
    })
}

fn validate_control_le(ctl: &CtlOpLe, value: &Value, ctx: &Context) -> ValidateResult {
    // Resolve the limit to an integer literal (rules are allowed).
    let le: i128 = chase_rules(&ctl.le, ctx, |le_node| match le_node {
        Node::Literal(Literal::Int(i)) => Ok(*i),
        _ => {
            let msg = format!("bad .le argument type ({})", le_node);
            Err(ValidateError::Structural(msg))
        }
    })?;

    chase_rules(&ctl.target, ctx, |target_node| {
        validate(value, target_node, ctx)?;
        // Ensure the target type is compatible with `.le`, then validate.
        match numeric_target_kind(target_node) {
            Some(NumericTargetKind::Uint) => validate_le_uint(le, value, ctx),
            Some(NumericTargetKind::Nint) => validate_le_nint(le, value, ctx),
            Some(NumericTargetKind::Int) => validate_le_int(le, value, ctx),
            Some(NumericTargetKind::Float) => Err(ValidateError::Structural(
                ".le for float is not supported yet".into(),
            )),
            None => {
                let msg = format!("bad .le target type ({})", target_node);
                Err(ValidateError::Structural(msg))
            }
        }
    })
}

fn validate_control_gt(ctl: &CtlOpGt, value: &Value, ctx: &Context) -> ValidateResult {
    // Resolve the limit to an integer literal (rules are allowed).
    let gt: i128 = chase_rules(&ctl.gt, ctx, |gt_node| match gt_node {
        Node::Literal(Literal::Int(i)) => Ok(*i),
        _ => {
            let msg = format!("bad .gt argument type ({})", gt_node);
            Err(ValidateError::Structural(msg))
        }
    })?;

    chase_rules(&ctl.target, ctx, |target_node| {
        validate(value, target_node, ctx)?;
        // Ensure the target type is compatible with `.gt`, then validate.
        match numeric_target_kind(target_node) {
            Some(NumericTargetKind::Uint) => validate_gt_uint(gt, value, ctx),
            Some(NumericTargetKind::Nint) => validate_gt_nint(gt, value, ctx),
            Some(NumericTargetKind::Int) => validate_gt_int(gt, value, ctx),
            Some(NumericTargetKind::Float) => Err(ValidateError::Structural(
                ".gt for float is not supported yet".into(),
            )),
            None => {
                let msg = format!("bad .gt target type ({})", target_node);
                Err(ValidateError::Structural(msg))
            }
        }
    })
}

fn validate_control_ge(ctl: &CtlOpGe, value: &Value, ctx: &Context) -> ValidateResult {
    // Resolve the limit to an integer literal (rules are allowed).
    let ge: i128 = chase_rules(&ctl.ge, ctx, |ge_node| match ge_node {
        Node::Literal(Literal::Int(i)) => Ok(*i),
        _ => {
            let msg = format!("bad .ge argument type ({})", ge_node);
            Err(ValidateError::Structural(msg))
        }
    })?;

    chase_rules(&ctl.target, ctx, |target_node| {
        validate(value, target_node, ctx)?;
        // Ensure the target type is compatible with `.ge`, then validate.
        match numeric_target_kind(target_node) {
            Some(NumericTargetKind::Uint) => validate_ge_uint(ge, value, ctx),
            Some(NumericTargetKind::Nint) => validate_ge_nint(ge, value, ctx),
            Some(NumericTargetKind::Int) => validate_ge_int(ge, value, ctx),
            Some(NumericTargetKind::Float) => Err(ValidateError::Structural(
                ".ge for float is not supported yet".into(),
            )),
            None => {
                let msg = format!("bad .ge target type ({})", target_node);
                Err(ValidateError::Structural(msg))
            }
        }
    })
}

/// Validate the control operator "regexp"
///
/// `regexp` applies a regular expression to a text string.
///
fn validate_control_regexp(re: &CtlOpRegexp, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Text(text) => {
            if re.re.is_match(text) {
                Ok(())
            } else {
                Err(ctx.mismatch("regex mismatch"))
            }
        }
        _ => Err(ctx.mismatch("tstr")),
    }
}

fn validate_size_uint(size: &Range, value: &Value, ctx: &Context) -> ValidateResult {
    let (start_i, end_i) = match (size.start.as_ref(), size.end.as_ref()) {
        (Node::Literal(Literal::Int(a)), Node::Literal(Literal::Int(b))) => (*a, *b),
        _ => {
            return Err(ValidateError::Structural(
                "bad .size range endpoints for uint".into(),
            ))
        }
    };

    let start_u: u64 = start_i
        .try_into()
        .map_err(|_| ValidateError::Structural(format!("bad .size limit {}", start_i)))?;
    let end_u: u64 = end_i
        .try_into()
        .map_err(|_| ValidateError::Structural(format!("bad .size limit {}", end_i)))?;

    if start_u > end_u || (start_u == end_u && !size.inclusive) {
        return Err(ctx.mismatch("uint over .size limit"));
    }

    match value {
        Value::Integer(x) => {
            if *x < 0 {
                return Err(ctx.mismatch(".size on negative integer"));
            }

            // Degenerate case (normalized literal `.size N` -> [N..N]):
            // For uint, spec defines `.size N` as value-range 0...(256**N), NOT "needs exactly N bytes".
            if start_u == end_u && size.inclusive {
                let n = end_u;

                // If N is 16 or larger, any non-negative i128 is < 2^127, hence < 2^(8N) for N>=16.
                if n >= 16 {
                    return Ok(());
                }

                // Require x < 256**N  (exclusive upper bound)
                let limit = 1i128 << (n * 8);
                return if *x < limit {
                    Ok(())
                } else {
                    Err(ctx.mismatch("uint over .size limit"))
                };
            }

            // Proper range semantics: constrain the *minimal required* number of bytes.
            // required bytes:
            // 0 -> 0
            // 1..255 -> 1
            // 256..65535 -> 2, etc.
            let v: u128 = *x as u128;
            let needed: u64 = if v == 0 {
                0
            } else {
                let bits = 128u32 - v.leading_zeros(); // 1..128
                (bits as u64).div_ceil(8)
            };

            // Enforce lower bound (inclusive)
            if needed < start_u {
                return Err(ctx.mismatch("uint under .size limit"));
            }

            // Enforce upper bound (inclusive/exclusive)
            let ok_max = if size.inclusive {
                needed <= end_u
            } else {
                needed < end_u
            };

            if ok_max {
                Ok(())
            } else {
                Err(ctx.mismatch("uint over .size limit"))
            }
        }
        _ => Err(ctx.mismatch("uint")),
    }
}

// Check the size of a text string.
fn validate_size_tstr(size: &Range, value: &Value, ctx: &Context) -> ValidateResult {
    let (start_i, end_i) = match (size.start.as_ref(), size.end.as_ref()) {
        (Node::Literal(Literal::Int(a)), Node::Literal(Literal::Int(b))) => (*a, *b),
        _ => {
            return Err(ValidateError::Structural(
                "bad .size range endpoints for tstr".into(),
            ))
        }
    };

    let min_u: u64 = start_i
        .try_into()
        .map_err(|_| ValidateError::Structural(format!("bad .size limit {}", start_i)))?;
    let max_u: u64 = end_i
        .try_into()
        .map_err(|_| ValidateError::Structural(format!("bad .size limit {}", end_i)))?;

    if min_u > max_u || (min_u == max_u && !size.inclusive) {
        return Err(ctx.mismatch("tstr over .size limit"));
    }

    match value {
        Value::Text(s) => {
            let len_u: u64 = s.len() as u64;

            if len_u < min_u {
                return Err(ctx.mismatch("tstr under .size limit"));
            }

            let ok_max = if size.inclusive {
                len_u <= max_u
            } else {
                len_u < max_u
            };
            if !ok_max {
                return Err(ctx.mismatch("tstr over .size limit"));
            }

            Ok(())
        }
        _ => Err(ctx.mismatch("tstr")),
    }
}

// Check the size of a byte string.
fn validate_size_bstr(size: &Range, value: &Value, ctx: &Context) -> ValidateResult {
    let (start_i, end_i) = match (size.start.as_ref(), size.end.as_ref()) {
        (Node::Literal(Literal::Int(a)), Node::Literal(Literal::Int(b))) => (*a, *b),
        _ => {
            return Err(ValidateError::Structural(
                "bad .size range endpoints for bstr".into(),
            ))
        }
    };

    let min_u: u64 = start_i
        .try_into()
        .map_err(|_| ValidateError::Structural(format!("bad .size limit {}", start_i)))?;
    let max_u: u64 = end_i
        .try_into()
        .map_err(|_| ValidateError::Structural(format!("bad .size limit {}", end_i)))?;

    if min_u > max_u || (min_u == max_u && !size.inclusive) {
        return Err(ctx.mismatch("bstr over .size limit"));
    }

    match value {
        Value::Bytes(b) => {
            let len_u: u64 = b.len().try_into().unwrap_or(u64::MAX);

            if len_u < min_u {
                return Err(ctx.mismatch("bstr under .size limit"));
            }

            let ok_max = if size.inclusive {
                len_u <= max_u
            } else {
                len_u < max_u
            };
            if !ok_max {
                return Err(ctx.mismatch("bstr over .size limit"));
            }

            Ok(())
        }
        _ => Err(ctx.mismatch("bstr")),
    }
}

fn validate_lt_uint(lt: i128, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Integer(x) => {
            // uint domain restriction
            if *x < 0 {
                Err(ctx.mismatch("uint"))
            } else if *x < lt {
                Ok(())
            } else {
                Err(ctx.mismatch("uint over .lt limit"))
            }
        }
        _ => Err(ctx.mismatch("uint")),
    }
}

fn validate_lt_nint(lt: i128, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Integer(x) => {
            // nint domain restriction: must be negative
            if *x >= 0 {
                Err(ctx.mismatch("nint"))
            } else if *x < lt {
                Ok(())
            } else {
                Err(ctx.mismatch("nint over .lt limit"))
            }
        }
        _ => Err(ctx.mismatch("nint")),
    }
}

fn validate_lt_int(lt: i128, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Integer(x) => {
            if *x < lt {
                Ok(())
            } else {
                Err(ctx.mismatch("int over .lt limit"))
            }
        }
        _ => Err(ctx.mismatch("int")),
    }
}

fn validate_le_uint(lt: i128, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Integer(x) => {
            // uint domain restriction
            if *x < 0 {
                Err(ctx.mismatch("uint"))
            } else if *x <= lt {
                Ok(())
            } else {
                Err(ctx.mismatch("uint over .le limit"))
            }
        }
        _ => Err(ctx.mismatch("uint")),
    }
}

fn validate_le_nint(lt: i128, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Integer(x) => {
            // nint domain restriction: must be negative
            if *x >= 0 {
                Err(ctx.mismatch("nint"))
            } else if *x <= lt {
                Ok(())
            } else {
                Err(ctx.mismatch("nint over .lt limit"))
            }
        }
        _ => Err(ctx.mismatch("nint")),
    }
}

fn validate_le_int(lt: i128, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Integer(x) => {
            if *x <= lt {
                Ok(())
            } else {
                Err(ctx.mismatch("int over .le limit"))
            }
        }
        _ => Err(ctx.mismatch("int")),
    }
}

fn validate_gt_uint(lt: i128, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Integer(x) => {
            // uint domain restriction
            if *x < 0 {
                Err(ctx.mismatch("uint"))
            } else if *x > lt {
                Ok(())
            } else {
                Err(ctx.mismatch("uint under .gt limit"))
            }
        }
        _ => Err(ctx.mismatch("uint")),
    }
}

fn validate_gt_nint(lt: i128, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Integer(x) => {
            // nint domain restriction: must be negative
            if *x >= 0 {
                Err(ctx.mismatch("nint"))
            } else if *x > lt {
                Ok(())
            } else {
                Err(ctx.mismatch("nint over .gt limit"))
            }
        }
        _ => Err(ctx.mismatch("nint")),
    }
}

fn validate_gt_int(lt: i128, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Integer(x) => {
            if *x > lt {
                Ok(())
            } else {
                Err(ctx.mismatch("int over .ge limit"))
            }
        }
        _ => Err(ctx.mismatch("int")),
    }
}

fn validate_ge_uint(lt: i128, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Integer(x) => {
            // uint domain restriction
            if *x < 0 {
                Err(ctx.mismatch("uint"))
            } else if *x >= lt {
                Ok(())
            } else {
                Err(ctx.mismatch("uint under .ge limit"))
            }
        }
        _ => Err(ctx.mismatch("uint")),
    }
}

fn validate_ge_nint(lt: i128, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Integer(x) => {
            // nint domain restriction: must be negative
            if *x >= 0 {
                Err(ctx.mismatch("nint"))
            } else if *x >= lt {
                Ok(())
            } else {
                Err(ctx.mismatch("nint over .ge limit"))
            }
        }
        _ => Err(ctx.mismatch("nint")),
    }
}

fn validate_ge_int(lt: i128, value: &Value, ctx: &Context) -> ValidateResult {
    match value {
        Value::Integer(x) => {
            if *x >= lt {
                Ok(())
            } else {
                Err(ctx.mismatch("int over .ge limit"))
            }
        }
        _ => Err(ctx.mismatch("int")),
    }
}

fn validate_choiceify_members(choices: &[Node], value: &Value, ctx: &Context) -> ValidateResult {
    // Iterate over the input nodes. We expect a list of KeyValue variants.
    // For each KeyValue, extract its .value member and try to validate that.
    // Because we are in a group context, referring to other groups by name is
    // also allowed; we will transparently unwrap those (recursively).
    for item in choices {
        let validate_result = match item {
            Node::KeyValue(kv) => validate(value, &kv.value, ctx),
            Node::Rule(rule) => {
                // A group may include another group by name. Handling this:
                // Dereference the rule. If it leads to a Group, then
                // recursively walk the nodes in that group. Otherwise,
                // return an error.
                validate_choiceify(rule, value, ctx)
            }
            _ => {
                // Reading the CDDL spec, you might expect this case to be
                // un-necessary. However, the flatten code always simplifies
                // a keyless KeyValue node into just a value. Which means
                // that any type might appear here.
                validate(value, item, ctx)
            }
        };

        // This part is the same as validate_choice().
        // If we matched, return Ok immediately.
        // If we didn't, keep searching (unless the error is fatal).
        match validate_result {
            Ok(()) => {
                return Ok(());
            }
            Err(e) => {
                // Only fail if the error is considered fatal.
                // Otherwise, we'll keep trying other options.
                if e.is_fatal() {
                    return Err(e);
                }
            }
        }
    }
    let expected = format!("choiceified group of {}", choices.len());
    Err(ctx.mismatch(expected))
}

/// Validate a "choice-ified group" (the CDDL "&" operator)
///
/// Each value in the named group will be used as a possible choice.
fn validate_choiceify(rule: &Rule, value: &Value, ctx: &Context) -> ValidateResult {
    let NodeContext { node, ctx } = ctx.lookup_rule(rule)?;
    match node {
        Node::Group(g) => validate_choiceify_members(&g.members, value, &ctx),
        Node::Rule(r) => validate_choiceify(r, value, &ctx),
        _ => Err(ValidateError::Structural(
            "improper choiceify target".into(),
        )),
    }
}

/// Validate an inline "choice-ified group" (the CDDL "&" operator)
///
/// Each value in the inline group will be used as a possible choice.
fn validate_choiceify_inline(array: &Array, value: &Value, ctx: &Context) -> ValidateResult {
    validate_choiceify_members(&array.members, value, ctx)
}
