import ts from 'typescript'

const methods = new Set(['get', 'post', 'put', 'patch', 'delete', 'head'])
const options = { noLib: true, noResolve: true, types: [] }

// Some client helpers pass a complete subpath through a single interpolation.
// Share their concrete branches across gateway dispatch and HTTP accounting.
// Keep IDs as one segment so a catch-all cannot absorb unrelated requests.
export function routeVariants(path) {
  switch (path) {
    case '/api/admin/provider-oauth/providers/{param}/{param}':
    case '/api/admin/provider-oauth/providers/{param}/{param}/{param}': {
      const prefix = '/api/admin/provider-oauth/providers/{param}/'
      const tail = path.slice(prefix.length)
      return ['batch-import/tasks', 'agent-identity-import/tasks']
        .map(action => prefix + tail.replace('{param}', action))
    }
    case '/api/admin/overview/{param}':
      return [
        'summary', 'timeseries', 'breakdown', 'users', 'users/{param}', 'consumption', 'costs',
        'operations/performance', 'operations/live', 'operations/resources',
      ].map(view => path.replace('{param}', view))
    case '/api/admin/system/purge/{param}':
      return ['config', 'users', 'request-bodies'].map(target => path.replace('{param}', target))
    default:
      return [path]
  }
}

// Use the file's lexical bindings, including for historical revisions. Do not
// load dependencies from the checkout or evaluate any source under review.
function parseFile(file, source) {
  const parsed = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true)
  const host = ts.createCompilerHost(options)
  host.getSourceFile = name => name === file ? parsed : undefined
  const program = ts.createProgram([file], options, host)
  const checker = program.getTypeChecker()
  return { parsed, declaration: node => checker.getSymbolAtLocation(node)?.valueDeclaration }
}

function constant(node, declaration) {
  if (!ts.isIdentifier(node)) return
  const binding = declaration(node)
  if (binding && ts.isVariableDeclaration(binding) &&
    ts.isVariableDeclarationList(binding.parent) && (binding.parent.flags & ts.NodeFlags.Const)) {
    return binding.initializer
  }
}

function pathOf(arg, declaration) {
  let value
  if (ts.isStringLiteralLike(arg)) value = arg.text
  else if (ts.isTemplateExpression(arg)) {
    value = arg.head.text
    for (const span of arg.templateSpans) {
      const prefix = !value && declaration && constant(span.expression, declaration)
      value += (prefix && ts.isStringLiteralLike(prefix) ? prefix.text : '{param}') + span.literal.text
    }
  } else if (declaration) {
    const initial = constant(arg, declaration)
    if (!initial) return null
    // e.g. query ? '/api/admin/tasks?...' : '/api/admin/tasks'
    if (ts.isConditionalExpression(initial)) {
      const yes = pathOf(initial.whenTrue)
      return yes && yes === pathOf(initial.whenFalse) ? yes : null
    }
    if (ts.isStringLiteralLike(initial) || ts.isTemplateExpression(initial)) return pathOf(initial, declaration)
  }
  if (!value || !/^\/(api|_gateway)\//.test(value)) return null
  return value.split(/[?#]/, 1)[0].replace(/\/+$/, '')
}

// A local path builder can return a complete path (taskPath(id)) or two
// literal scope prefixes (base(scope)). Never evaluate the helper or guess
// at a function with statements, external dependencies or unresolved arms.
function helperPaths(arg, declaration) {
  const template = ts.isTemplateExpression(arg) && !arg.head.text ? arg : null
  const call = template ? template.templateSpans[0].expression : arg
  if (!ts.isCallExpression(call) || !ts.isIdentifier(call.expression)) return []
  const binding = declaration(call.expression)
  const helper = binding && ts.isFunctionDeclaration(binding) ? binding : constant(call.expression, declaration)
  if (!helper || !(ts.isFunctionDeclaration(helper) || ts.isArrowFunction(helper))) return []
  let body = helper.body
  if (body && ts.isBlock(body)) {
    const [statement] = body.statements
    if (body.statements.length !== 1 || !ts.isReturnStatement(statement)) return []
    body = statement.expression
  }
  if (!body) return []
  const branches = ts.isConditionalExpression(body) ? [body.whenTrue, body.whenFalse] : [body]
  const paths = branches.map(node => pathOf(node, declaration))
  if (paths.some(path => !path)) return []
  if (!template) return paths
  const suffix = template.templateSpans.map(span => span.literal.text).join('{param}').split(/[?#]/, 1)[0]
  return paths.map(path => (path + suffix).replace(/\/+$/, ''))
}

// The second Axios argument is data for these verbs only. Omit literal
// empty bodies so a no-payload action does not force buffering in the gateway.
function sendsBody(method, arg) {
  if (!arg || !['post', 'put', 'patch'].includes(method)) return false
  if (ts.isIdentifier(arg) && arg.text === 'undefined') return false
  if (arg.kind === ts.SyntaxKind.NullKeyword) return false
  return !ts.isObjectLiteralExpression(arg) || arg.properties.length > 0
}

export function collectApiPaths(file, source) {
  const { parsed, declaration } = parseFile(file, source)
  const direct = new Set()
  const all = new Set()
  const withBody = new Set()
  const sites = []
  function record(key, node) {
    all.add(key)
    sites.push({
      key,
      start: parsed.getLineAndCharacterOfPosition(node.getStart(parsed)),
      end: parsed.getLineAndCharacterOfPosition(node.end),
    })
  }
  const forwarders = new Map()
  const calls = []
  function visit(node) {
    if (ts.isCallExpression(node) && node.arguments.length) {
      const arg = node.arguments[0]
      if (ts.isPropertyAccessExpression(node.expression)) {
        const method = node.expression.name.text
        if (methods.has(method)) {
          const literal = pathOf(arg)
          const route = literal || pathOf(arg, declaration)
          const paths = route ? [route] : helperPaths(arg, declaration)
          for (const path of paths) {
            const key = method.toUpperCase() + ' ' + path
            record(key, node)
            if (sendsBody(method, node.arguments[1])) withBody.add(key)
            if (literal) direct.add(key)
          }
          if (!paths.length && ts.isIdentifier(arg)) {
            // A same-file function may pass its first argument straight through
            // to the HTTP client, as in the plugin catalog's paged reader.
            const param = declaration(arg)
            if (param && ts.isParameter(param) && ts.isFunctionDeclaration(param.parent) &&
              param.parent.parameters[0] === param) {
              forwarders.set(param.parent, { method, body: sendsBody(method, node.arguments[1]) })
            }
          }
        }
      } else if (ts.isIdentifier(node.expression)) {
        calls.push(node)
      }
    }
    ts.forEachChild(node, visit)
  }
  visit(parsed)
  for (const call of calls) {
    const forwarder = forwarders.get(declaration(call.expression))
    const route = forwarder && pathOf(call.arguments[0], declaration)
    if (!route) continue
    const key = forwarder.method.toUpperCase() + ' ' + route
    record(key, call)
    if (forwarder.body) withBody.add(key)
  }
  return { direct, all, withBody, sites }
}
