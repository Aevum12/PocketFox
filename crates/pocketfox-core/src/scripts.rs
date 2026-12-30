use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::{VariableDefinition, VariableScopes};

use rquickjs::{Context, Ctx, Exception, Function, Runtime};

#[path = "scripts/async_execution.rs"]
mod async_execution;
pub(crate) use async_execution::{ScriptHttpEnvironment, execute_with_http_context};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(1);
const DEFAULT_MEMORY_LIMIT: usize = 32 * 1024 * 1024;
pub(crate) const MAX_RESPONSE_CONTEXT_BYTES: u64 = 8 * 1024 * 1024;
const DEFAULT_STACK_LIMIT: usize = 256 * 1024;
const DEFAULT_OUTPUT_LIMIT: usize = 32 * 1024;
const TEST_RESULT_OVERHEAD_BYTES: usize = 64;
const SCRIPT_BOOTSTRAP: &str = r#"
const __pfInitialVariableState = JSON.parse(__pfInitialVariables);
const __pfCookieValues = Object.assign(Object.create(null), JSON.parse(__pfInitialCookies));
const __pfVariableScopes = __pfInitialVariableState.scopes;
for (const scope of Object.keys(__pfVariableScopes)) {
  __pfVariableScopes[scope] = Object.assign(Object.create(null), __pfVariableScopes[scope]);
}
const __pfVariables = Object.assign(Object.create(null), __pfInitialVariableState.variables);
const __pfScopeOrder = ["local", "data", "environment", "collection", "workspace"];
const __pfRefreshVariable = (name) => {
  const key = String(name);
  for (const scope of __pfScopeOrder) {
    if (Object.prototype.hasOwnProperty.call(__pfVariableScopes[scope], key)) {
      __pfVariables[key] = __pfVariableScopes[scope][key];
      return;
    }
  }
  delete __pfVariables[key];
};
const __pfFindVariable = (name) => {
  const key = String(name);
  return Object.prototype.hasOwnProperty.call(__pfVariables, key) ? __pfVariables[key] : undefined;
};
const __pfReplaceIn = (variables, template) => {
  if (typeof template === "string") {
    return template.replace(/\{\{\s*([^{}]+?)\s*\}\}/g, (placeholder, name) => {
      const key = name.trim();
      return Object.prototype.hasOwnProperty.call(variables, key) ? variables[key] : placeholder;
    });
  }
  if (Array.isArray(template)) {
    return template.map((value) => __pfReplaceIn(variables, value));
  }
  if (template !== null && typeof template === "object") {
    return Object.fromEntries(
      Object.entries(template).map(([key, value]) => [key, __pfReplaceIn(variables, value)])
    );
  }
  return template;
};
const __pfScopeApi = (scope, writable = true) => ({
  get: (name) => __pfVariableScopes[scope][String(name)],
  has: (name) => Object.prototype.hasOwnProperty.call(__pfVariableScopes[scope], String(name)),
  replaceIn: (template) => __pfReplaceIn(__pfVariableScopes[scope], template),
  ...(writable ? {
    set: (name, value) => {
      const key = String(name);
      __pfVariableScopes[scope][key] = String(value);
      __pfRefreshVariable(key);
    },
    unset: (name) => {
      const key = String(name);
      delete __pfVariableScopes[scope][key];
      __pfRefreshVariable(key);
    },
    clear: () => {
      const names = Object.keys(__pfVariableScopes[scope]);
      __pfVariableScopes[scope] = Object.create(null);
      for (const name of names) __pfRefreshVariable(name);
    },
  } : {}),
  toObject: () => Object.fromEntries(Object.entries(__pfVariableScopes[scope])),
});
const __pfRequest = JSON.parse(__pfInitialRequest);
const __pfResponse = JSON.parse(__pfInitialResponse);
const __pfTransportError = JSON.parse(__pfInitialTransportError);
const __pfRecordTest = __pfRecordTestNative;
const __pfDeepEqual = (left, right) => {
  if (Object.is(left, right)) return true;
  if (left === null || right === null || typeof left !== "object" || typeof right !== "object") return false;
  if (Array.isArray(left) !== Array.isArray(right)) return false;
  const leftKeys = Object.keys(left);
  const rightKeys = Object.keys(right);
  return leftKeys.length === rightKeys.length && leftKeys.every((key) =>
    Object.prototype.hasOwnProperty.call(right, key) && __pfDeepEqual(left[key], right[key]));
};
const __pfExpect = (initial, customMessage) => {
  let actual = initial;
  let negated = false;
  let deep = false;
  const chain = {};
  const assert = (condition, expectation) => {
    const passed = negated ? !condition : condition;
    const wasNegated = negated;
    negated = false;
    deep = false;
    if (!passed) throw new Error(customMessage == null
      ? `expected value ${wasNegated ? "not " : ""}${expectation}`
      : String(customMessage));
  };
  const typeOf = (value) => value === null ? "null" : Array.isArray(value) ? "array" : typeof value;
  Object.defineProperties(chain, {
    to: { get: () => chain }, be: { get: () => chain }, been: { get: () => chain },
    is: { get: () => chain }, that: { get: () => chain }, which: { get: () => chain },
    and: { get: () => chain }, has: { get: () => chain }, have: { get: () => chain },
    with: { get: () => chain }, at: { get: () => chain }, of: { get: () => chain },
    same: { get: () => chain },
    not: { get: () => { negated = !negated; return chain; } },
    deep: { get: () => { deep = true; return chain; } },
    true: { get: () => { assert(actual === true, "to be true"); return chain; } },
    false: { get: () => { assert(actual === false, "to be false"); return chain; } },
    null: { get: () => { assert(actual === null, "to be null"); return chain; } },
    undefined: { get: () => { assert(actual === undefined, "to be undefined"); return chain; } },
    exist: { get: () => { assert(actual !== null && actual !== undefined, "to exist"); return chain; } },
    exists: { get: () => { assert(actual !== null && actual !== undefined, "to exist"); return chain; } },
    ok: { get: () => { assert(Boolean(actual), "to be truthy"); return chain; } },
    empty: { get: () => {
      const supported = typeof actual === "string" || Array.isArray(actual)
        || (actual !== null && typeof actual === "object");
      const length = typeof actual === "string" || Array.isArray(actual)
        ? actual.length
        : actual !== null && typeof actual === "object" ? Object.keys(actual).length : undefined;
      assert(supported && length === 0, "to be empty");
      return chain;
    } },
  });
  Object.assign(chain, {
    equal(expected) {
      assert(deep ? __pfDeepEqual(actual, expected) : Object.is(actual, expected), "to equal the expected value");
      return chain;
    },
    eql(expected) { deep = true; return chain.equal(expected); },
    include(expected) {
      const found = typeof actual === "string" ? actual.includes(String(expected))
        : Array.isArray(actual) ? actual.some((item) => deep ? __pfDeepEqual(item, expected) : Object.is(item, expected))
        : actual != null && typeof actual === "object" && expected != null && typeof expected === "object"
          ? Object.keys(expected).every((key) => Object.prototype.hasOwnProperty.call(actual, key)
            && (deep ? __pfDeepEqual(actual[key], expected[key]) : Object.is(actual[key], expected[key])))
          : false;
      assert(found, "to include the expected value");
      return chain;
    },
    property(name, expected) {
      const hasProperty = actual != null && Object.prototype.hasOwnProperty.call(Object(actual), name);
      const wasNegated = negated;
      assert(hasProperty, `to have property ${String(name)}`);
      if (hasProperty && !wasNegated) {
        actual = actual[name];
        if (arguments.length > 1) chain.equal(expected);
      }
      return chain;
    },
    lengthOf(expected) {
      assert(actual != null && actual.length === expected, `to have length ${expected}`);
      return chain;
    },
    a(expected) {
      assert(typeOf(actual) === String(expected).toLowerCase(), `to be a ${expected}`);
      return chain;
    },
    an(expected) { return chain.a(expected); },
    above(expected) {
      assert(typeof actual === "number" && actual > expected, `to be above ${expected}`);
      return chain;
    },
    least(expected) {
      assert(typeof actual === "number" && actual >= expected, `to be at least ${expected}`);
      return chain;
    },
    below(expected) {
      assert(typeof actual === "number" && actual < expected, `to be below ${expected}`);
      return chain;
    },
    most(expected) {
      assert(typeof actual === "number" && actual <= expected, `to be at most ${expected}`);
      return chain;
    },
    within(start, end) {
      assert(typeof actual === "number" && actual >= start && actual <= end, `to be within ${start}..${end}`);
      return chain;
    },
    oneOf(expected) {
      const matches = Array.isArray(expected) && expected.some((value) =>
        deep ? __pfDeepEqual(actual, value) : Object.is(actual, value));
      assert(matches, "to be one of the expected values");
      return chain;
    },
    members(expected) {
      let matches = Array.isArray(actual) && Array.isArray(expected) && actual.length === expected.length;
      if (matches) {
        const matched = new Array(expected.length).fill(false);
        matches = actual.every((value) => {
          const index = expected.findIndex((candidate, candidateIndex) =>
            !matched[candidateIndex]
              && (deep ? __pfDeepEqual(value, candidate) : Object.is(value, candidate)));
          if (index < 0) return false;
          matched[index] = true;
          return true;
        });
      }
      assert(matches, "to have the same members");
      return chain;
    },
    match(expression) {
      const matched = expression instanceof RegExp && expression.test(String(actual));
      if (expression instanceof RegExp) expression.lastIndex = 0;
      assert(matched, "to match the regular expression");
      return chain;
    },
  });
  return chain;
};
const __pfHeaderReadApi = (items) => ({
  all: items,
  get: (name) => {
    const normalized = String(name).toLowerCase();
    const matches = items.filter((item) => item.key.toLowerCase() === normalized);
    return matches.length ? matches[matches.length - 1].value : undefined;
  },
  has(name, value) {
    const normalized = String(name).toLowerCase();
    return items.some((item) => item.key.toLowerCase() === normalized
      && (arguments.length === 1 || item.value === String(value)));
  },
  toJSON: () => items.map((item) => ({ ...item })),
});
const __pfHeaders = (items) => ({
  ...__pfHeaderReadApi(items),
  add: (header) => items.push({
    key: String(header.key ?? header.name ?? ""),
    value: String(header.value ?? ""),
  }),
  remove: (name) => {
    const normalized = String(name).toLowerCase();
    for (let index = items.length - 1; index >= 0; index--) {
      if (items[index].key.toLowerCase() === normalized) items.splice(index, 1);
    }
  },
  upsert: (header) => {
    const key = String(header.key ?? header.name ?? "");
    const value = String(header.value ?? "");
    const existing = items.find((item) => item.key.toLowerCase() === key.toLowerCase());
    if (existing) existing.value = value;
    else items.push({ key, value });
  },
});
globalThis.console = {
  log: (...values) => __pfWriteLogNative(values.map(String).join(" ")),
  info: (...values) => __pfWriteLogNative(values.map(String).join(" ")),
  warn: (...values) => __pfWriteLogNative(values.map(String).join(" ")),
  error: (...values) => __pfWriteLogNative(values.map(String).join(" ")),
};
globalThis.pm = {
  cookies: {
    has: (name) => Object.prototype.hasOwnProperty.call(__pfCookieValues, String(name)),
    get: (name) => __pfCookieValues[String(name)],
    toObject: () => Object.fromEntries(Object.entries(__pfCookieValues)),
  },
  variables: {
    get: __pfFindVariable,
    has: (name) => __pfFindVariable(name) !== undefined,
    set: (name, value) => {
      const key = String(name);
      __pfVariableScopes.local[key] = String(value);
      __pfRefreshVariable(key);
    },
    replaceIn: (template) => __pfReplaceIn(__pfVariables, template),
    toObject: () => {
      return Object.fromEntries(Object.entries(__pfVariables));
    },
  },
  environment: __pfScopeApi("environment"),
  collectionVariables: __pfScopeApi("collection"),
  globals: __pfScopeApi("workspace"),
  iterationData: {
    ...__pfScopeApi("data", false),
    toJSON: () => ({
      values: Object.entries(__pfVariableScopes.data).map(([key, value]) => ({ key, value })),
    }),
    unset: (name) => {
      const key = String(name);
      delete __pfVariableScopes.data[key];
      __pfRefreshVariable(key);
    },
  },
  test: (name, callback) => {
    try {
      callback();
      __pfRecordTest(String(name), true, "");
    } catch (error) {
      __pfRecordTest(String(name), false, String(error));
    }
  },
  sendRequest: () => {
    throw new Error("pm.sendRequest is only available during HTTP request execution");
  },
  expect: __pfExpect,
};
if (__pfRequest) {
  __pfRequest.headers ??= [];
  pm.request = {};
  Object.defineProperties(pm.request, {
    method: {
      enumerable: true,
      get: () => __pfRequest.method,
      set: (value) => { __pfRequest.method = String(value); },
    },
    url: {
      enumerable: true,
      get: () => __pfRequest.url,
      set: (value) => { __pfRequest.url = String(value); },
    },
    headers: {
      enumerable: true,
      get: () => __pfHeaders(__pfRequest.headers),
    },
  });
}
if (__pfResponse) {
  pm.response = {
    code: __pfResponse.code,
    status: __pfResponse.status,
    headers: __pfHeaderReadApi(__pfResponse.headers ?? []),
    responseTime: __pfResponse.responseTime,
    responseSize: __pfResponse.responseSize,
    text: () => __pfResponse.text,
    json: () => JSON.parse(__pfResponse.text),
  };
  let responseAssertionNegated = false;
  const assertResponse = (matches, positiveMessage, negativeMessage) => {
    const negated = responseAssertionNegated;
    responseAssertionNegated = false;
    if (negated ? matches : !matches) {
      throw new Error(negated ? negativeMessage : positiveMessage);
    }
  };
  const deepEqualResponseJson = (left, right) => {
    if (Object.is(left, right)) return true;
    if (left === null || right === null || typeof left !== "object" || typeof right !== "object") return false;
    if (Array.isArray(left) !== Array.isArray(right)) return false;
    const leftKeys = Object.keys(left);
    const rightKeys = Object.keys(right);
    return leftKeys.length === rightKeys.length && leftKeys.every((key) =>
      Object.prototype.hasOwnProperty.call(right, key) && deepEqualResponseJson(left[key], right[key]));
  };
  const responseAssertions = {
    get not() {
      responseAssertionNegated = true;
      return responseAssertions;
    },
    get responseTime() {
      const expectation = __pfExpect(__pfResponse.responseTime);
      if (responseAssertionNegated) {
        responseAssertionNegated = false;
        return expectation.not;
      }
      return expectation;
    },
    status(expected) {
      const matches = typeof expected === "number"
        ? __pfResponse.code === expected
        : __pfResponse.status === String(expected);
      assertResponse(matches, "expected response status to match", "expected response status not to match");
      return responseAssertions;
    },
    header(name, expected) {
      const matches = (__pfResponse.headers ?? []).filter((header) =>
        String(header.key ?? header.name).toLowerCase() === String(name).toLowerCase());
      const found = matches.length > 0 && (arguments.length < 2 || matches.some((header) =>
        String(header.value) === String(expected)));
      assertResponse(
        found,
        `expected response to have header ${String(name)}`,
        `expected response not to have header ${String(name)}`,
      );
      return responseAssertions;
    },
    body(expected) {
      const argumentCount = arguments.length;
      const text = __pfResponse.text;
      let matches = text.length > 0;
      if (argumentCount > 0) {
        if (typeof expected === "string") {
          matches = text === expected;
        } else if (expected instanceof RegExp) {
          matches = expected.test(text);
        } else {
          responseAssertionNegated = false;
          throw new Error("expected a string or RegExp response body matcher");
        }
      }
      assertResponse(
        matches,
        "expected response body to match",
        "expected response body not to match",
      );
      return responseAssertions;
    },
    jsonBody(pathOrExpected, expectedValue) {
      const argumentCount = arguments.length;
      if (argumentCount > 1 && typeof pathOrExpected !== "string") {
        responseAssertionNegated = false;
        throw new Error("expected a JSON path when providing an expected value");
      }
      let body;
      let validJson = true;
      try {
        body = JSON.parse(__pfResponse.text);
      } catch (_) {
        validJson = false;
      }
      let matches = validJson;
      if (matches && argumentCount > 0) {
        let actual = body;
        if (typeof pathOrExpected === "string") {
          if (pathOrExpected.startsWith("/")) {
            const parts = pathOrExpected.slice(1).split("/").map((part) =>
              part.replace(/~1/g, "/").replace(/~0/g, "~"));
            for (const part of parts) {
              if (actual === null || actual === undefined) {
                matches = false;
                break;
              }
              if (Array.isArray(actual)) {
                if (!/^(0|[1-9][0-9]*)$/.test(part) || Number(part) >= actual.length) {
                  matches = false;
                  break;
                }
                actual = actual[Number(part)];
              } else if (typeof actual === "object" && Object.prototype.hasOwnProperty.call(actual, part)) {
                actual = actual[part];
              } else {
                matches = false;
                break;
              }
            }
          } else if (pathOrExpected !== "") {
            for (const part of pathOrExpected.split(".")) {
              if (actual === null || actual === undefined || !(part in Object(actual))) {
                matches = false;
                break;
              }
              actual = actual[part];
            }
          }
          if (argumentCount > 1) {
            matches = matches && deepEqualResponseJson(actual, expectedValue);
          }
        } else {
          matches = deepEqualResponseJson(actual, pathOrExpected);
        }
      }
      assertResponse(
        matches,
        "expected response body to be valid JSON and match",
        "expected response body not to match JSON assertion",
      );
      return responseAssertions;
    },
  };
  const responseTo = {
    get not() {
      responseAssertionNegated = true;
      return responseTo;
    },
    have: responseAssertions,
    be: {},
  };
  const responseStatusRanges = {
    info: [100, 199],
    success: [200, 299],
    redirection: [300, 399],
    clientError: [400, 499],
    serverError: [500, 599],
    error: [400, 599],
    ok: [200, 200],
    accepted: [202, 202],
    badRequest: [400, 400],
    unauthorized: [401, 401],
    forbidden: [403, 403],
    notFound: [404, 404],
    rateLimited: [429, 429],
  };
  for (const [name, [minimum, maximum]] of Object.entries(responseStatusRanges)) {
    Object.defineProperty(responseTo.be, name, {
      enumerable: true,
      get: () => {
        assertResponse(
          __pfResponse.code >= minimum && __pfResponse.code <= maximum,
          `expected response to be ${name}`,
          `expected response not to be ${name}`,
        );
        return responseAssertions;
      },
    });
  }
  Object.defineProperty(responseTo.be, "withBody", {
    enumerable: true,
    get: () => {
      assertResponse(
        __pfResponse.text.length > 0,
        "expected response to have a body",
        "expected response not to have a body",
      );
      return responseAssertions;
    },
  });
  Object.defineProperty(responseTo.be, "json", {
    enumerable: true,
    get: () => {
      const hasJsonContentType = (__pfResponse.headers ?? []).some((header) =>
        String(header.key ?? header.name).toLowerCase() === "content-type"
          && String(header.value).toLowerCase().includes("json"));
      assertResponse(
        hasJsonContentType && __pfResponse.text.length > 0,
        "expected response to have a JSON content type and body",
        "expected response not to have a JSON content type and body",
      );
      return responseAssertions;
    },
  });
  pm.response.to = responseTo;
}
if (__pfTransportError) pm.error = __pfTransportError;
"#;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScriptLimits {
    pub timeout: Duration,
    pub memory_bytes: usize,
    pub stack_bytes: usize,
    pub output_bytes: usize,
}

impl Default for ScriptLimits {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            memory_bytes: DEFAULT_MEMORY_LIMIT,
            stack_bytes: DEFAULT_STACK_LIMIT,
            output_bytes: DEFAULT_OUTPUT_LIMIT,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScriptTestResult {
    pub name: String,
    pub passed: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScriptHeader {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScriptRequestContext {
    pub method: String,
    pub url: String,
    pub headers: Vec<ScriptHeader>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScriptResponseContext {
    pub code: u16,
    pub status: String,
    pub headers: Vec<ScriptHeader>,
    pub text: String,
    pub response_time_ms: u128,
    pub response_size: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScriptTransportErrorContext {
    pub message: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ScriptContext {
    pub request: Option<ScriptRequestContext>,
    pub response: Option<ScriptResponseContext>,
    pub transport_error: Option<ScriptTransportErrorContext>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScriptStageSource {
    pub scope: String,
    pub name: String,
    pub source: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RequestScriptPlan {
    pub pre_request: Vec<ScriptStageSource>,
    pub post_response: Vec<ScriptStageSource>,
}

impl RequestScriptPlan {
    pub fn append(
        &mut self,
        scope: impl Into<String>,
        name: impl Into<String>,
        pre_request: impl Into<String>,
        post_response: impl Into<String>,
    ) {
        let scope = scope.into();
        let name = name.into();
        let pre_request = pre_request.into();
        let post_response = post_response.into();
        if !pre_request.trim().is_empty() {
            self.pre_request.push(ScriptStageSource {
                scope: scope.clone(),
                name: name.clone(),
                source: pre_request,
            });
        }
        if !post_response.trim().is_empty() {
            self.post_response.push(ScriptStageSource {
                scope,
                name,
                source: post_response,
            });
        }
    }

    pub fn pre_request_source(&self) -> String {
        compose_script_stage(&self.pre_request)
    }

    pub fn post_response_source(&self) -> String {
        compose_script_stage(&self.post_response)
    }

    pub fn has_pre_request(&self) -> bool {
        !self.pre_request.is_empty()
    }
}

fn compose_script_stage(sources: &[ScriptStageSource]) -> String {
    sources
        .iter()
        .map(|script| {
            let label = format!("{} {}", script.scope, script.name).replace(['\n', '\r'], " ");
            format!("// PocketFox script: {label}\n{{\n{}\n}}", script.source)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScriptExecutionResult {
    pub variables: BTreeMap<String, String>,
    pub variable_scopes: VariableScopes,
    pub context: ScriptContext,
    pub tests: Vec<ScriptTestResult>,
    pub console: Vec<String>,
    pub elapsed: Duration,
    pub output_truncated: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ScriptError {
    InvalidLimits,
    MemoryLimit,
    ResponseBodyTooLarge { size_bytes: u64, limit_bytes: u64 },
    ResponseContext(String),
    Timeout,
    JavaScript(String),
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidLimits => write!(formatter, "script limits must be greater than zero"),
            Self::MemoryLimit => write!(formatter, "script exceeded its memory limit"),
            Self::ResponseBodyTooLarge {
                size_bytes,
                limit_bytes,
            } => write!(
                formatter,
                "response body ({size_bytes} bytes) exceeds the script context limit ({limit_bytes} bytes)"
            ),
            Self::ResponseContext(message) => {
                write!(
                    formatter,
                    "script response context is unavailable: {message}"
                )
            }
            Self::Timeout => write!(formatter, "script exceeded its time limit"),
            Self::JavaScript(message) => write!(formatter, "JavaScript error: {message}"),
        }
    }
}

impl std::error::Error for ScriptError {}

#[derive(Default)]
struct CapturedOutput {
    bytes: usize,
    truncated: bool,
    console: Vec<String>,
    tests: Vec<ScriptTestResult>,
}

pub fn execute_script(
    source: &str,
    variables: BTreeMap<String, String>,
    limits: ScriptLimits,
) -> Result<ScriptExecutionResult, ScriptError> {
    execute_script_with_context(source, variables, ScriptContext::default(), limits)
}

pub fn execute_script_with_context(
    source: &str,
    variables: BTreeMap<String, String>,
    script_context: ScriptContext,
    limits: ScriptLimits,
) -> Result<ScriptExecutionResult, ScriptError> {
    let mut scopes = VariableScopes::default();
    scopes.local.extend(
        variables
            .into_iter()
            .map(|(name, value)| (name, VariableDefinition::new(value))),
    );
    execute_script_with_context_and_variable_scopes(source, scopes, script_context, limits)
}

pub fn execute_script_with_context_and_variable_scopes(
    source: &str,
    scopes: VariableScopes,
    script_context: ScriptContext,
    limits: ScriptLimits,
) -> Result<ScriptExecutionResult, ScriptError> {
    if limits.timeout.is_zero()
        || limits.memory_bytes == 0
        || limits.stack_bytes == 0
        || limits.output_bytes == 0
    {
        return Err(ScriptError::InvalidLimits);
    }

    let started = Instant::now();
    let timed_out = Arc::new(AtomicBool::new(false));
    let timer_flag = Arc::clone(&timed_out);
    let runtime = Runtime::new().map_err(|error| ScriptError::JavaScript(error.to_string()))?;
    runtime.set_memory_limit(limits.memory_bytes);
    runtime.set_max_stack_size(limits.stack_bytes);
    runtime.set_interrupt_handler(Some(Box::new(move || {
        let expired = started.elapsed() >= limits.timeout;
        if expired {
            timer_flag.store(true, Ordering::Relaxed);
        }
        expired
    })));

    let context =
        Context::full(&runtime).map_err(|error| ScriptError::JavaScript(error.to_string()))?;
    let output = Rc::new(RefCell::new(CapturedOutput::default()));
    let output_limit = limits.output_bytes;
    let encoded_variables = serde_json::to_string(&serde_json::json!({
        "variables": effective_variables(&scopes),
        "scopes": variable_scope_values(&scopes),
    }))
    .map_err(|error| ScriptError::JavaScript(error.to_string()))?;
    let encoded_request = serde_json::to_string(&script_context.request.as_ref().map(|request| {
        serde_json::json!({
            "method": request.method,
            "url": request.url,
            "headers": request.headers.iter().map(|header| {
                serde_json::json!({ "key": header.key, "value": header.value })
            }).collect::<Vec<_>>(),
        })
    }))
    .map_err(|error| ScriptError::JavaScript(error.to_string()))?;
    let encoded_response =
        serde_json::to_string(&script_context.response.as_ref().map(|response| {
            serde_json::json!({
                "code": response.code,
                "status": response.status,
                "headers": response.headers.iter().map(|header| {
                    serde_json::json!({ "key": header.key, "value": header.value })
                }).collect::<Vec<_>>(),
                "text": response.text,
                "responseTime": response.response_time_ms,
                "responseSize": response.response_size,
            })
        }))
        .map_err(|error| ScriptError::JavaScript(error.to_string()))?;
    let encoded_transport_error = serde_json::to_string(
        &script_context
            .transport_error
            .as_ref()
            .map(|error| serde_json::json!({ "message": error.message })),
    )
    .map_err(|error| ScriptError::JavaScript(error.to_string()))?;

    let execution = context.with(|ctx| {
        install_globals(
            &ctx,
            Rc::clone(&output),
            output_limit,
            &encoded_variables,
            &EncodedScriptContext {
                request: &encoded_request,
                response: &encoded_response,
                transport_error: &encoded_transport_error,
                cookies: "[]",
            },
        )
        .map_err(|error| map_engine_error(&ctx, error, &timed_out))?;
        ctx.eval::<(), _>(SCRIPT_BOOTSTRAP)
            .map_err(|error| map_engine_error(&ctx, error, &timed_out))?;
        ctx.eval::<(), _>(source)
            .map_err(|error| map_engine_error(&ctx, error, &timed_out))?;
        ctx.eval::<String, _>(
            "JSON.stringify({ scopes: __pfVariableScopes, request: __pfRequest })",
        )
        .map_err(|error| map_engine_error(&ctx, error, &timed_out))
    });
    let result_json = execution?;
    let result: serde_json::Value = serde_json::from_str(&result_json)
        .map_err(|error| ScriptError::JavaScript(error.to_string()))?;
    let variable_scopes = apply_variable_scope_values(
        scopes,
        serde_json::from_value(
            result
                .get("scopes")
                .cloned()
                .ok_or_else(|| ScriptError::JavaScript("script variables are missing".into()))?,
        )
        .map_err(|error| ScriptError::JavaScript(error.to_string()))?,
    );
    let variables = effective_variables(&variable_scopes);
    let context = decode_request_context(result.get("request"), script_context);
    let captured = output.borrow();

    Ok(ScriptExecutionResult {
        variables,
        variable_scopes,
        context,
        tests: captured.tests.clone(),
        console: captured.console.clone(),
        elapsed: started.elapsed(),
        output_truncated: captured.truncated,
    })
}

type ScriptVariableScopes = BTreeMap<String, BTreeMap<String, String>>;

fn variable_scope_values(scopes: &VariableScopes) -> ScriptVariableScopes {
    BTreeMap::from([
        ("local".into(), scope_values(&scopes.local)),
        ("data".into(), scope_values(&scopes.data)),
        ("environment".into(), scope_values(&scopes.environment)),
        ("collection".into(), scope_values(&scopes.collection)),
        ("workspace".into(), scope_values(&scopes.workspace)),
    ])
}

fn scope_values(values: &BTreeMap<String, VariableDefinition>) -> BTreeMap<String, String> {
    values
        .iter()
        .map(|(name, definition)| (name.clone(), definition.value.clone()))
        .collect()
}

fn apply_variable_scope_values(
    mut scopes: VariableScopes,
    values: ScriptVariableScopes,
) -> VariableScopes {
    apply_scope_values(&mut scopes.local, values.get("local"));
    apply_scope_values(&mut scopes.data, values.get("data"));
    apply_scope_values(&mut scopes.environment, values.get("environment"));
    apply_scope_values(&mut scopes.collection, values.get("collection"));
    apply_scope_values(&mut scopes.workspace, values.get("workspace"));
    scopes
}

fn apply_scope_values(
    target: &mut BTreeMap<String, VariableDefinition>,
    updated: Option<&BTreeMap<String, String>>,
) {
    let Some(updated) = updated else { return };
    target.retain(|name, _| updated.contains_key(name));
    for (name, value) in updated {
        target
            .entry(name.clone())
            .and_modify(|definition| definition.value.clone_from(value))
            .or_insert_with(|| VariableDefinition::new(value));
    }
}

fn effective_variables(scopes: &VariableScopes) -> BTreeMap<String, String> {
    scopes
        .names()
        .into_iter()
        .filter_map(|name| {
            scopes
                .resolve(name)
                .ok()
                .flatten()
                .map(|resolved| (name.to_owned(), resolved.value))
        })
        .collect()
}

fn decode_request_context(
    value: Option<&serde_json::Value>,
    mut context: ScriptContext,
) -> ScriptContext {
    let Some(original) = context.request.as_ref() else {
        return context;
    };
    let Some(request) = value.filter(|value| value.is_object()) else {
        return context;
    };
    let headers = request
        .get("headers")
        .and_then(serde_json::Value::as_array)
        .map(|headers| {
            headers
                .iter()
                .filter_map(|header| {
                    Some(ScriptHeader {
                        key: header.get("key")?.as_str()?.to_owned(),
                        value: header.get("value")?.as_str()?.to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_else(|| original.headers.clone());
    context.request = Some(ScriptRequestContext {
        method: request
            .get("method")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(&original.method)
            .to_owned(),
        url: request
            .get("url")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(&original.url)
            .to_owned(),
        headers,
    });
    context
}

fn map_engine_error(ctx: &Ctx<'_>, error: rquickjs::Error, timed_out: &AtomicBool) -> ScriptError {
    if matches!(&error, rquickjs::Error::Allocation) {
        return ScriptError::MemoryLimit;
    }
    if timed_out.load(Ordering::Relaxed) {
        return ScriptError::Timeout;
    }
    let message = match error {
        rquickjs::Error::Exception => {
            let exception = ctx.catch().into_object().and_then(Exception::from_object);
            exception
                .map(|exception| {
                    let message = exception
                        .message()
                        .unwrap_or_else(|| "JavaScript exception".into());
                    match exception.stack() {
                        Some(stack) => format!("{message}\n{stack}"),
                        None => message,
                    }
                })
                .unwrap_or_else(|| "JavaScript exception".to_owned())
        }
        error => error.to_string(),
    };
    if message.to_ascii_lowercase().contains("out of memory") {
        return ScriptError::MemoryLimit;
    }
    ScriptError::JavaScript(message)
}

struct EncodedScriptContext<'a> {
    request: &'a str,
    response: &'a str,
    transport_error: &'a str,
    cookies: &'a str,
}

fn install_globals(
    ctx: &Ctx<'_>,
    output: Rc<RefCell<CapturedOutput>>,
    output_limit: usize,
    encoded_variables: &str,
    script_context: &EncodedScriptContext<'_>,
) -> rquickjs::Result<()> {
    let globals = ctx.globals();
    globals.set("__pfInitialVariables", encoded_variables)?;
    globals.set("__pfInitialRequest", script_context.request)?;
    globals.set("__pfInitialResponse", script_context.response)?;
    globals.set("__pfInitialTransportError", script_context.transport_error)?;
    globals.set("__pfInitialCookies", script_context.cookies)?;

    let log_output = Rc::clone(&output);
    let write_log = Function::new(ctx.clone(), move |line: String| {
        append_limited_output(&mut log_output.borrow_mut(), line, output_limit);
    })?;
    globals.set("__pfWriteLogNative", write_log)?;

    let record_output = output;
    let record_test = Function::new(
        ctx.clone(),
        move |name: String, passed: bool, error: String| {
            let mut captured = record_output.borrow_mut();
            let test = ScriptTestResult {
                name,
                passed,
                error: (!error.is_empty()).then_some(error),
            };
            let size = test
                .name
                .len()
                .saturating_add(test.error.as_ref().map_or(0, String::len))
                .saturating_add(TEST_RESULT_OVERHEAD_BYTES);
            if captured.bytes.saturating_add(size) > output_limit {
                captured.truncated = true;
                return;
            }
            captured.bytes += size;
            captured.tests.push(test);
        },
    )?;
    globals.set("__pfRecordTestNative", record_test)?;

    Ok(())
}

fn append_limited_output(captured: &mut CapturedOutput, mut line: String, output_limit: usize) {
    let remaining = output_limit.saturating_sub(captured.bytes);
    if line.len() > remaining {
        let mut boundary = remaining;
        while !line.is_char_boundary(boundary) {
            boundary -= 1;
        }
        line.truncate(boundary);
        captured.truncated = true;
    }
    captured.bytes += line.len();
    if !line.is_empty() {
        captured.console.push(line);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{
        ScriptContext, ScriptError, ScriptHeader, ScriptLimits, ScriptRequestContext,
        ScriptResponseContext, ScriptTransportErrorContext, execute_script,
        execute_script_with_context, execute_script_with_context_and_variable_scopes,
    };
    use crate::{VariableDefinition, VariableScopes};

    #[test]
    fn scripts_read_and_update_variables_and_report_tests() {
        let variables = BTreeMap::from([
            ("token".to_owned(), "old".to_owned()),
            ("empty".to_owned(), String::new()),
        ]);
        let result = execute_script(
            r#"
              console.log("started");
              pm.variables.set("token", "new");
              pm.test("token updates", () => {
                if (pm.variables.get("token") !== "new") throw new Error("wrong token");
                if (!pm.variables.has("token") || pm.variables.has("missing")) throw new Error("wrong presence");
                if (!pm.variables.has("empty") || pm.variables.get("empty") !== "") throw new Error("empty value lost");
                if (pm.variables.replaceIn("Bearer {{ token }}/{{empty}}/{{missing}}") !== "Bearer new//{{missing}}") throw new Error("replacement failed");
                const copy = pm.variables.toObject();
                copy.token = "changed";
                if (pm.variables.get("token") !== "new") throw new Error("toObject mutated runtime");
              });
            "#,
            variables,
            ScriptLimits::default(),
        )
        .expect("script should execute");

        assert_eq!(result.variables["token"], "new");
        assert_eq!(result.tests[0].name, "token updates");
        assert!(result.tests[0].passed, "{:?}", result.tests[0].error);
        assert_eq!(result.console, ["started"]);
    }

    #[test]
    fn scoped_script_apis_read_and_update_their_own_scopes() {
        let mut scopes = VariableScopes::default();
        scopes
            .workspace
            .insert("token".into(), VariableDefinition::new("global"));
        scopes
            .collection
            .insert("token".into(), VariableDefinition::new("collection"));
        scopes
            .environment
            .insert("token".into(), VariableDefinition::new("environment"));
        scopes
            .data
            .insert("iteration_id".into(), VariableDefinition::new("row-7"));

        let result = execute_script_with_context_and_variable_scopes(
            r#"
              pm.test("scope access and mutation", () => {
                if (pm.variables.get("token") !== "environment") throw new Error("wrong precedence");
                if (pm.environment.get("token") !== "environment") throw new Error("environment missing");
                if (pm.collectionVariables.get("token") !== "collection") throw new Error("collection missing");
                if (pm.globals.get("token") !== "global") throw new Error("global missing");
                if (pm.environment.replaceIn("{{token}}/{{unknown}}") !== "environment/{{unknown}}") throw new Error("environment replaceIn used the wrong scope");
                if (pm.collectionVariables.replaceIn("{{token}}/{{unknown}}") !== "collection/{{unknown}}") throw new Error("collection replaceIn used the wrong scope");
                if (pm.globals.replaceIn("{{token}}/{{unknown}}") !== "global/{{unknown}}") throw new Error("global replaceIn used the wrong scope");
                const object = pm.environment.replaceIn({
                  authorization: "Bearer {{token}}",
                  values: ["{{token}}", "{{unknown}}", 7],
                  enabled: true,
                });
                if (object.authorization !== "Bearer environment") throw new Error("object string was not replaced");
                if (object.values[0] !== "environment" || object.values[1] !== "{{unknown}}" || object.values[2] !== 7) throw new Error("nested array replacement changed the wrong values");
                if (object.enabled !== true) throw new Error("non-string object value was changed");
                if (pm.iterationData.get("iteration_id") !== "row-7") throw new Error("iteration data missing");
                if (typeof pm.iterationData.set !== "undefined") throw new Error("iteration data must be read-only");
                pm.environment.set("token", "staging");
                if (pm.environment.replaceIn("Bearer {{ token }}") !== "Bearer staging") throw new Error("environment replacement ignored mutation");
                pm.collectionVariables.set("collection_only", "saved-later");
                pm.globals.set("workspace_only", "saved-later");
                pm.variables.set("token", "request");
                if (pm.variables.get("token") !== "request") throw new Error("local value did not win");
              });
            "#,
            scopes,
            ScriptContext::default(),
            ScriptLimits::default(),
        )
        .expect("scoped script should execute");

        assert!(result.tests[0].passed, "{:?}", result.tests[0].error);
        assert_eq!(result.variable_scopes.environment["token"].value, "staging");
        assert_eq!(
            result.variable_scopes.collection["collection_only"].value,
            "saved-later"
        );
        assert_eq!(
            result.variable_scopes.workspace["workspace_only"].value,
            "saved-later"
        );
        assert_eq!(result.variable_scopes.local["token"].value, "request");
        assert_eq!(result.variables["token"], "request");
    }

    #[test]
    fn iteration_data_unset_is_local_to_the_data_scope_and_reveals_lower_precedence() {
        let mut scopes = VariableScopes::default();
        scopes
            .environment
            .insert("token".into(), VariableDefinition::new("environment"));
        scopes
            .data
            .insert("token".into(), VariableDefinition::new("row"));
        scopes
            .data
            .insert("keep".into(), VariableDefinition::new("row-value"));

        let result = execute_script_with_context_and_variable_scopes(
            r#"
              pm.test("iteration data can be unset", () => {
                if (pm.variables.get("token") !== "row") throw new Error("data scope did not win");
                if (typeof pm.iterationData.set !== "undefined") throw new Error("iteration data must not be writable with set");
                if (typeof pm.iterationData.clear !== "undefined") throw new Error("iteration data must not support clear");
                const serialized = pm.iterationData.toJSON();
                if (serialized.values.length !== 2 || !serialized.values.some((entry) => entry.key === "token" && entry.value === "row")) throw new Error("iteration data JSON has the wrong shape");
                pm.iterationData.unset("token");
                if (pm.variables.get("token") !== "environment") throw new Error("unset did not reveal the environment value");
                if (pm.iterationData.has("token")) throw new Error("unset data key still exists");
                if (!pm.iterationData.has("keep")) throw new Error("unrelated data key was removed");
              });
            "#,
            scopes,
            ScriptContext::default(),
            ScriptLimits::default(),
        )
        .expect("iteration data unset should execute");

        assert!(result.tests[0].passed, "{:?}", result.tests[0].error);
        assert!(!result.variable_scopes.data.contains_key("token"));
        assert_eq!(result.variable_scopes.data["keep"].value, "row-value");
        assert_eq!(
            result.variable_scopes.environment["token"].value,
            "environment"
        );
        assert_eq!(result.variables["token"], "environment");
    }

    #[test]
    fn pm_expect_supports_common_assertion_chains() {
        let result = execute_script(
            r#"
              const payload = { user: { id: 7 }, tags: ["local", "api"] };
              pm.test("common assertions", () => {
                pm.expect(201).to.equal(201);
                pm.expect(payload).to.deep.equal({ user: { id: 7 }, tags: ["local", "api"] });
                pm.expect(payload).to.have.property("user").that.has.property("id", 7);
                pm.expect(payload.tags).to.include("api").and.to.have.lengthOf(2);
                pm.expect(["email", "sms"]).to.have.members(["sms", "email"]);
                pm.expect([{ id: 7 }]).to.have.deep.members([{ id: 7 }]);
                pm.expect([1, 1]).to.have.members([1, 1]);
                let duplicateMismatchFailed = false;
                try { pm.expect([1, 1]).to.have.members([1, 2]); } catch (_) { duplicateMismatchFailed = true; }
                if (!duplicateMismatchFailed) throw new Error("members should preserve duplicate counts");
                let memberNegationFailed = false;
                try { pm.expect([1, 2]).to.not.have.members([2, 1]); } catch (_) { memberNegationFailed = true; }
                if (!memberNegationFailed) throw new Error("members negation should fail for identical members");
                pm.expect(201).to.be.oneOf([201, 202]);
                pm.expect(201).to.not.be.oneOf([400, 404]);
                pm.expect({ id: 7 }).to.be.deep.oneOf([{ id: 7 }]);
                let negatedOneOfFailed = false;
                try { pm.expect(201).to.not.be.oneOf([201]); } catch (_) { negatedOneOfFailed = true; }
                if (!negatedOneOfFailed) throw new Error("oneOf negation should fail for a listed value");
                pm.expect("created-7").to.match(/^created-\d+$/);
                pm.expect(7).to.be.within(1, 10);
                pm.expect(false).to.not.be.true;
              });
            "#,
            BTreeMap::new(),
            ScriptLimits::default(),
        )
        .expect("expect assertion script should execute");

        assert_eq!(result.tests.len(), 1);
        assert!(result.tests[0].passed, "{:?}", result.tests[0].error);
    }

    #[test]
    fn pm_expect_failures_are_reported_as_named_test_failures() {
        let result = execute_script(
            r#"pm.test("status range", () => pm.expect(200).to.be.above(200));"#,
            BTreeMap::new(),
            ScriptLimits::default(),
        )
        .expect("assertion failure should be captured by pm.test");

        assert_eq!(result.tests.len(), 1);
        assert!(!result.tests[0].passed);
        assert_eq!(
            result.tests[0].error.as_deref(),
            Some("Error: expected value to be above 200")
        );
    }

    #[test]
    fn request_script_context_can_read_and_update_headers() {
        let result = execute_script_with_context(
            r#"
              pm.request.headers.add({ key: "X-Added", value: "one" });
              pm.request.headers.upsert({ key: "x-existing", value: "updated" });
              pm.request.headers.remove("X-Remove");
              pm.test("request is available", () => {
                if (pm.request.method !== "POST") throw new Error("method missing");
                if (pm.request.headers.get("x-existing") !== "updated") throw new Error("header lookup failed");
                if (!pm.request.headers.has("X-EXISTING", "updated")) throw new Error("header presence failed");
                if (pm.request.headers.has("X-Missing")) throw new Error("missing header found");
              });
            "#,
            BTreeMap::new(),
            ScriptContext {
                request: Some(ScriptRequestContext {
                    method: "POST".into(),
                    url: "https://example.test/items".into(),
                    headers: vec![
                        ScriptHeader {
                            key: "X-Existing".into(),
                            value: "old".into(),
                        },
                        ScriptHeader {
                            key: "X-Remove".into(),
                            value: "remove".into(),
                        },
                    ],
                }),
                response: None,
                transport_error: None,
            },
            ScriptLimits::default(),
        )
        .expect("request context script should execute");
        let request = result.context.request.unwrap();
        assert_eq!(request.method, "POST");
        assert_eq!(
            request
                .headers
                .iter()
                .map(|header| (header.key.as_str(), header.value.as_str()))
                .collect::<Vec<_>>(),
            [("X-Existing", "updated"), ("X-Added", "one")]
        );
        assert!(result.tests[0].passed);
    }

    #[test]
    fn post_response_context_exposes_status_headers_and_body() {
        let result = execute_script_with_context(
            r#"
              pm.test("response is readable", () => {
                if (pm.response.code !== 201) throw new Error("wrong code");
                if (pm.response.json().id !== "created") throw new Error("wrong body");
                if (pm.response.headers.all[0].key !== "Content-Type") throw new Error("wrong header");
                pm.response.to.have.status(201);
                pm.response.to.have.header("content-type", "application/json");
                pm.response.to.have.jsonBody();
                pm.response.to.have.jsonBody("id");
                pm.response.to.have.jsonBody("id", "created");
                pm.response.to.have.jsonBody("/id", "created");
                pm.response.to.have.jsonBody("/a~1b/~0key/0", "fox");
                pm.response.to.have.jsonBody({ id: "created", "a/b": { "~key": ["fox"] } });
                pm.response.to.have.jsonBody("");
                pm.response.to.not.have.status(404);
                pm.response.to.not.have.header("x-missing");
                pm.response.to.not.have.jsonBody("error");
                for (const assertion of [
                  () => pm.response.to.not.have.status(201),
                  () => pm.response.to.not.have.header("content-type"),
                  () => pm.response.to.have.jsonBody({ id: "wrong" }),
                  () => pm.response.to.have.jsonBody("/a~1b/~0key/01", "fox"),
                ]) {
                  let failed = false;
                  try { assertion(); } catch (_) { failed = true; }
                  if (!failed) throw new Error("assertion should have failed");
                }
                pm.response.to.be.success;
                pm.response.to.be.withBody;
                pm.response.to.be.json;
                pm.response.to.not.be.error;
                let bodyAssertionFailed = false;
                try { pm.response.to.not.be.withBody; } catch (_) { bodyAssertionFailed = true; }
                if (!bodyAssertionFailed) throw new Error("body negation should fail for nonempty response");
                let jsonAssertionFailed = false;
                try { pm.response.to.not.be.json; } catch (_) { jsonAssertionFailed = true; }
                if (!jsonAssertionFailed) throw new Error("JSON negation should fail for JSON response");
                if (pm.response.headers.get("CONTENT-TYPE") !== "application/json") throw new Error("header lookup failed");
                if (!pm.response.headers.has("content-type", "application/json")) throw new Error("header presence failed");
                if (pm.response.headers.get("X-TAG") !== "last") throw new Error("duplicate header lookup failed");
                if (!pm.response.headers.has("x-tag", "first")) throw new Error("duplicate header presence failed");
              });
            "#,
            BTreeMap::new(),
            ScriptContext {
                request: None,
                response: Some(ScriptResponseContext {
                    code: 201,
                    status: "Created".into(),
                    headers: vec![
                        ScriptHeader {
                            key: "Content-Type".into(),
                            value: "application/json".into(),
                        },
                        ScriptHeader {
                            key: "X-Tag".into(),
                            value: "first".into(),
                        },
                        ScriptHeader {
                            key: "x-tag".into(),
                            value: "last".into(),
                        },
                    ],
                    text: r#"{"id":"created","a/b":{"~key":["fox"]}}"#.into(),
                    response_time_ms: 14,
                    response_size: 17,
                }),
                transport_error: None,
            },
            ScriptLimits::default(),
        )
        .expect("response context script should execute");
        assert!(result.tests[0].passed, "{:?}", result.tests[0].error);
    }

    #[test]
    fn negative_response_json_assertion_fails_when_path_exists() {
        let result = execute_script_with_context(
            r#"pm.test("negation detects existing path", () => {
              let failed = false;
              try {
                pm.response.to.not.have.jsonBody("id");
              } catch (_) {
                failed = true;
              }
              if (!failed) throw new Error("negative assertion should fail");
            });"#,
            BTreeMap::new(),
            ScriptContext {
                response: Some(ScriptResponseContext {
                    code: 200,
                    status: "OK".into(),
                    headers: Vec::new(),
                    text: r#"{"id":1}"#.into(),
                    response_time_ms: 1,
                    response_size: 8,
                }),
                ..ScriptContext::default()
            },
            ScriptLimits::default(),
        )
        .expect("negative response assertion should execute");
        assert!(result.tests[0].passed, "{:?}", result.tests[0].error);
    }

    #[test]
    fn response_status_shortcuts_match_status_ranges_and_codes() {
        let result = execute_script_with_context(
            r#"pm.test("Postman response status shortcuts", () => {
              pm.response.to.be.clientError;
              pm.response.to.be.error;
              pm.response.to.be.rateLimited;
              pm.response.to.not.be.serverError;
              pm.response.to.not.be.ok;
              let failed = false;
              try { pm.response.to.be.notFound; } catch (_) { failed = true; }
              if (!failed) throw new Error("wrong status shortcut should fail");
            });"#,
            BTreeMap::new(),
            ScriptContext {
                response: Some(ScriptResponseContext {
                    code: 429,
                    status: "Too Many Requests".into(),
                    headers: Vec::new(),
                    text: String::new(),
                    response_time_ms: 1,
                    response_size: 0,
                }),
                ..ScriptContext::default()
            },
            ScriptLimits::default(),
        )
        .expect("response status shortcuts should execute");
        assert!(result.tests[0].passed, "{:?}", result.tests[0].error);
    }

    #[test]
    fn response_ok_shortcut_matches_exactly_200() {
        let result = execute_script_with_context(
            r#"pm.test("200 is ok", () => { pm.response.to.be.ok; });"#,
            BTreeMap::new(),
            ScriptContext {
                response: Some(ScriptResponseContext {
                    code: 200,
                    status: "OK".into(),
                    headers: Vec::new(),
                    text: String::new(),
                    response_time_ms: 1,
                    response_size: 0,
                }),
                ..ScriptContext::default()
            },
            ScriptLimits::default(),
        )
        .expect("200 response shortcut should execute");
        assert!(result.tests[0].passed, "{:?}", result.tests[0].error);

        for (status, shortcut) in [
            (202, "accepted"),
            (400, "badRequest"),
            (401, "unauthorized"),
            (403, "forbidden"),
            (404, "notFound"),
            (429, "rateLimited"),
        ] {
            let source =
                format!("pm.test(\"{shortcut}\", () => {{ pm.response.to.be.{shortcut}; }});");
            let result = execute_script_with_context(
                &source,
                BTreeMap::new(),
                ScriptContext {
                    response: Some(ScriptResponseContext {
                        code: status,
                        status: "status".into(),
                        headers: Vec::new(),
                        text: String::new(),
                        response_time_ms: 1,
                        response_size: 0,
                    }),
                    ..ScriptContext::default()
                },
                ScriptLimits::default(),
            )
            .expect("status shortcut should execute");
            assert!(
                result.tests[0].passed,
                "{shortcut}: {:?}",
                result.tests[0].error
            );
        }
    }

    #[test]
    fn response_body_shortcuts_check_body_and_json_content_type() {
        let result = execute_script_with_context(
            r#"pm.test("empty body is not a JSON response", () => {
              pm.response.to.not.be.withBody;
              pm.response.to.not.be.json;
              let failed = false;
              try { pm.response.to.be.json; } catch (_) { failed = true; }
              if (!failed) throw new Error("JSON assertion should require a body");
            });"#,
            BTreeMap::new(),
            ScriptContext {
                response: Some(ScriptResponseContext {
                    code: 204,
                    status: "No Content".into(),
                    headers: vec![ScriptHeader {
                        key: "Content-Type".into(),
                        value: "application/json; charset=utf-8".into(),
                    }],
                    text: String::new(),
                    response_time_ms: 1,
                    response_size: 0,
                }),
                ..ScriptContext::default()
            },
            ScriptLimits::default(),
        )
        .expect("body shortcut assertions should execute");
        assert!(result.tests[0].passed, "{:?}", result.tests[0].error);
    }

    #[test]
    fn response_body_assertion_matches_full_string_and_regular_expression() {
        let result = execute_script_with_context(
            r#"pm.test("body assertions", () => {
              pm.response.to.have.body("{\"message\":\"hello\"}");
              pm.response.to.have.body(/^\{.*hello.*\}$/);
              pm.response.to.not.have.body("hello");
              let invalidMatcherFailed = false;
              try { pm.response.to.have.body(42); } catch (_) { invalidMatcherFailed = true; }
              if (!invalidMatcherFailed) throw new Error("invalid body matcher should fail");
            });"#,
            BTreeMap::new(),
            ScriptContext {
                response: Some(ScriptResponseContext {
                    code: 200,
                    status: "OK".into(),
                    headers: Vec::new(),
                    text: r#"{"message":"hello"}"#.into(),
                    response_time_ms: 1,
                    response_size: 19,
                }),
                ..ScriptContext::default()
            },
            ScriptLimits::default(),
        )
        .expect("body assertions should execute");
        assert!(result.tests[0].passed, "{:?}", result.tests[0].error);
    }

    #[test]
    fn negative_json_body_assertion_accepts_invalid_json() {
        let result = execute_script_with_context(
            r#"pm.test("invalid JSON is not a JSON body", () => {
              pm.response.to.not.have.jsonBody();
            });"#,
            BTreeMap::new(),
            ScriptContext {
                response: Some(ScriptResponseContext {
                    code: 200,
                    status: "OK".into(),
                    headers: Vec::new(),
                    text: "not json".into(),
                    response_time_ms: 1,
                    response_size: 8,
                }),
                ..ScriptContext::default()
            },
            ScriptLimits::default(),
        )
        .expect("negative response assertion should execute");
        assert!(result.tests[0].passed, "{:?}", result.tests[0].error);
    }

    #[test]
    fn post_response_context_supports_response_time_assertion_chains() {
        let result = execute_script_with_context(
            r#"
              pm.test("response time bounds", () => {
                pm.response.to.have.responseTime.above(100);
                pm.response.to.have.responseTime.not.above(200);
              });
            "#,
            BTreeMap::new(),
            ScriptContext {
                request: None,
                response: Some(ScriptResponseContext {
                    code: 200,
                    status: "OK".into(),
                    headers: Vec::new(),
                    text: String::new(),
                    response_time_ms: 150,
                    response_size: 0,
                }),
                transport_error: None,
            },
            ScriptLimits::default(),
        )
        .expect("response-time assertion script should execute");

        assert_eq!(result.tests.len(), 1);
        assert!(result.tests[0].passed, "{:?}", result.tests[0].error);
    }

    #[test]
    fn post_response_context_exposes_transport_error_separately() {
        let result = execute_script_with_context(
            r#"pm.test("transport error is available", () => {
              if (pm.response !== undefined) throw new Error("response should be absent");
              if (pm.error.message !== "connection refused") throw new Error("error missing");
            });"#,
            BTreeMap::new(),
            ScriptContext {
                request: None,
                response: None,
                transport_error: Some(ScriptTransportErrorContext {
                    message: "connection refused".into(),
                }),
            },
            ScriptLimits::default(),
        )
        .expect("transport error context should execute");
        assert!(result.tests[0].passed);
    }

    #[test]
    fn infinite_loop_is_stopped_by_timeout() {
        let limits = ScriptLimits {
            timeout: std::time::Duration::from_millis(10),
            ..ScriptLimits::default()
        };
        assert_eq!(
            execute_script("while (true) {}", BTreeMap::new(), limits),
            Err(ScriptError::Timeout)
        );
    }

    #[test]
    fn heap_exhaustion_returns_a_memory_limit_error() {
        let limits = ScriptLimits {
            timeout: std::time::Duration::from_secs(5),
            memory_bytes: 2 * 1024 * 1024,
            ..ScriptLimits::default()
        };
        assert_eq!(
            execute_script(
                "const chunks = []; while (true) chunks.push(new Uint8Array(65536));",
                BTreeMap::new(),
                limits,
            ),
            Err(ScriptError::MemoryLimit)
        );
    }

    #[test]
    fn zero_limits_are_rejected() {
        let limits = ScriptLimits {
            memory_bytes: 0,
            ..ScriptLimits::default()
        };
        assert_eq!(
            execute_script("", BTreeMap::new(), limits),
            Err(ScriptError::InvalidLimits)
        );
    }

    #[test]
    fn javascript_errors_keep_the_message_and_stack() {
        let error = execute_script(
            "const initialized = true;\nthrow new Error('script failed')",
            BTreeMap::new(),
            ScriptLimits::default(),
        )
        .expect_err("script should fail");
        let ScriptError::JavaScript(message) = error else {
            panic!("expected JavaScript error");
        };
        assert!(message.contains("script failed"));
        assert!(message.contains("eval_script:2:"), "{message}");
    }

    #[test]
    fn console_output_is_truncated_at_its_limit() {
        let limits = ScriptLimits {
            output_bytes: 3,
            ..ScriptLimits::default()
        };
        let result = execute_script(
            "console.log('ab'); console.log('cd')",
            BTreeMap::new(),
            limits,
        )
        .expect("script should execute");
        assert_eq!(result.console, ["ab", "c"]);
        assert!(result.output_truncated);
    }

    #[test]
    fn empty_script_tests_consume_output_budget() {
        let limits = ScriptLimits {
            output_bytes: 256,
            ..ScriptLimits::default()
        };
        let result = execute_script(
            "for (let i = 0; i < 100; i++) pm.test('', () => {});",
            BTreeMap::new(),
            limits,
        )
        .expect("test budget exhaustion should not fail the script runtime");

        assert_eq!(result.tests.len(), 4);
        assert!(result.output_truncated);
    }
}
