/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

// Tree-sitter grammar for FSL (Formal Specification Language, editions 4 and 5).
// Covers kernel specs, compose, refinement, domain, requirements, business,
// governance, dbsystem, and machine blocks, plus comments, annotations,
// declarations, contextual keywords, and relative file imports (`from "..."`).
module.exports = grammar({
  name: 'fsl',

  extras: $ => [
    /\s+/,
    $.comment,
    $.block_comment,
  ],

  word: $ => $.identifier,

  rules: {
    source_file: $ => repeat($._top_item),

    _top_item: $ => choice(
      $.edition_header,
      $.spec_declaration,
      $.verify_block,
      $._member_item,
    ),

    edition_header: $ => seq(
      'fsl',
      field('version', $.number_literal),
    ),

    annotation: $ => prec.right(seq(
      '@',
      field('name', $._ident),
      optional($.paren_group),
    )),

    spec_declaration: $ => seq(
      field('keyword', choice(
        'spec',
        'compose',
        'refinement',
        'domain',
        'requirements',
        'business',
        'governance',
        'dbsystem',
        'machine',
      )),
      field('name', $._ident),
      optional(field('tag', $.string_literal)),
      field('body', $.spec_body),
    ),

    verify_block: $ => seq(
      'verify',
      field('body', $.block),
    ),

    spec_body: $ => seq(
      '{',
      repeat($._member_item),
      '}',
    ),

    _member_item: $ => choice(
      $.annotation,
      $.use_declaration,
      $.import_declaration,
      $.seam_declaration,
      $.type_declaration,
      $.enum_declaration,
      $.struct_declaration,
      $.const_declaration,
      $.def_declaration,
      $.state_declaration,
      $.init_declaration,
      $.action_declaration,
      $.property_declaration,
      $.terminal_declaration,
      $.entity_declaration,
      $.container_declaration,
      $.domain_item_declaration,
      $._fallback_item,
    ),

    // compose: `use ShoppingCart as cart from "cart_v1.fsl"`
    use_declaration: $ => seq(
      'use',
      field('target', $._ident),
      optional(seq('as', field('alias', $._ident))),
      'from',
      field('path', $.string_literal),
    ),

    // generic import form: `import "foo.fsl"` or `import Foo from "foo.fsl"`
    import_declaration: $ => seq(
      'import',
      optional(seq(field('target', $._ident), 'from')),
      field('path', $.string_literal),
    ),

    // inline refinement / delegation / before-after seams:
    // `implements ExpenseToBe from "1_business.fsl" { }`
    seam_declaration: $ => prec.right(seq(
      field('keyword', choice('implements', 'delegates', 'before', 'after')),
      field('target', $._ident),
      'from',
      field('path', $.string_literal),
      optional(field('body', $.block)),
    )),

    type_declaration: $ => prec.right(seq(
      optional('symmetric'),
      'type',
      field('name', $._ident),
      '=',
      repeat1($._expr_token),
    )),

    enum_declaration: $ => seq(
      optional('symmetric'),
      'enum',
      field('name', $._ident),
      field('body', $.block),
    ),

    struct_declaration: $ => seq(
      field('keyword', choice('struct', 'record')),
      field('name', $._ident),
      field('body', $.block),
    ),

    const_declaration: $ => prec.right(seq(
      'const',
      field('name', $._ident),
      optional(seq(':', $.type_expr)),
      '=',
      repeat1($._expr_token),
    )),

    def_declaration: $ => prec.right(seq(
      'def',
      field('name', $._ident),
      optional($.paren_group),
      optional(seq(choice(':', '->'), $.type_expr)),
      choice(
        prec.right(seq('=', repeat1($._expr_token))),
        field('body', $.block),
      ),
    )),

    type_expr: $ => choice(
      seq(optional('-'), $.number_literal, '..', optional('-'), $.number_literal),
      seq($._ident, optional(seq('.', $._ident)), optional($.angle_group)),
    ),

    state_declaration: $ => seq(
      'state',
      field('body', $.state_body),
    ),

    state_body: $ => seq(
      '{',
      repeat(choice(
        $.state_field,
        ',',
        ';',
      )),
      '}',
    ),

    state_field: $ => prec.right(seq(
      field('name', $._ident),
      ':',
      field('type', $.type_expr),
      optional(seq('=', $.state_init_expr)),
    )),

    state_init_expr: $ => choice(
      seq(optional('-'), $.number_literal),
      $.string_literal,
      $.paren_group,
      $.bracket_group,
      seq($._ident, optional(seq('.', $._ident)), optional($.paren_group)),
    ),

    init_declaration: $ => seq(
      'init',
      optional($.string_literal),
      field('body', $.block),
    ),

    // Handles:
    // - `action foo(x: T) { ... }`
    // - `fair action foo(x: T) { ... }`
    // - `action foo(x: T) = a.foo(x) || b.bar(x) { ... }`
    // - `action foo(x: T) -> bar(x)` (refinement mapping)
    action_declaration: $ => prec.right(seq(
      optional('fair'),
      'action',
      field('name', $._ident),
      optional($.paren_group),
      optional(choice(
        prec.right(seq('=', repeat1($._expr_token), optional(field('body', $.block)))),
        prec.right(seq('->', repeat1($._expr_token))),
        field('body', $.block),
      )),
    )),

    property_declaration: $ => seq(
      field('keyword', choice(
        'invariant',
        'trans',
        'unless',
        'until',
        'reachable',
        'leadsTo',
        'scenario',
        'forbidden',
      )),
      field('name', $._ident),
      optional($.string_literal),
      field('body', $.block),
    ),

    terminal_declaration: $ => seq(
      'terminal',
      field('body', $.block),
    ),

    entity_declaration: $ => prec.right(seq(
      field('keyword', choice('entity', 'actor', 'number', 'error')),
      field('name', $._ident),
      optional(field('body', $.block)),
    )),

    container_declaration: $ => seq(
      field('keyword', choice(
        'aggregate',
        'effect',
        'saga',
        'database',
        'table',
        'environment',
        'artifact',
      )),
      field('name', $._ident),
      field('body', $.spec_body),
    ),

    domain_item_declaration: $ => prec.right(seq(
      field('keyword', choice(
        'command',
        'event',
        'decide',
        'evolve',
        'step',
        'rule',
        'policy',
        'goal',
        'measure',
        'concept',
        'process',
        'migration',
        'resource',
      )),
      field('name', $._ident),
      optional($.string_literal),
      optional($.paren_group),
      optional(field('body', $.block)),
    )),

    _fallback_item: $ => choice(
      $.block,
      $.paren_group,
      $.bracket_group,
      $._atom_token,
    ),

    block: $ => seq(
      '{',
      repeat($._any_token),
      '}',
    ),

    paren_group: $ => seq(
      '(',
      repeat($._paren_token),
      ')',
    ),

    bracket_group: $ => seq(
      '[',
      repeat($._bracket_token),
      ']',
    ),

    angle_group: $ => seq(
      '<',
      repeat($._angle_token),
      '>',
    ),

    _any_token: $ => choice(
      $.block,
      $.paren_group,
      $.bracket_group,
      $._atom_token,
      $._keyword_token,
    ),

    _paren_token: $ => choice(
      $.block,
      $.paren_group,
      $.bracket_group,
      $._atom_token,
      $._keyword_token,
    ),

    _bracket_token: $ => choice(
      $.block,
      $.paren_group,
      $.bracket_group,
      $._atom_token,
      $._keyword_token,
    ),

    _angle_token: $ => choice(
      $.angle_group,
      $.paren_group,
      $.bracket_group,
      $._ident,
      $.number_literal,
      $.string_literal,
      ',',
      '..',
      '.',
      ':',
      '-',
    ),

    // Expression tokens for `const`, `def`, `type`, and `action = ...` RHS.
    // Excludes top-level/spec declaration starters so consecutive declarations
    // terminate cleanly, while allowing common contextual words (`step`, `error`,
    // `number`, `process`, etc.) as value identifiers.
    _expr_token: $ => choice(
      $.paren_group,
      $.bracket_group,
      $._atom_token,
      $._expr_contextual_keyword,
    ),

    _ident: $ => choice(
      $.identifier,
      alias($._contextual_keyword, $.identifier),
    ),

    _expr_contextual_keyword: _ => choice(
      'step', 'error', 'number', 'resource', 'actor', 'entity', 'event',
      'command', 'rule', 'policy', 'goal', 'measure', 'concept', 'process',
      'migration', 'table', 'database', 'effect', 'saga', 'decide', 'evolve',
      'record', 'artifact', 'environment', 'machine', 'business', 'domain',
      'governance', 'requirements', 'refinement', 'compose', 'from', 'as',
      'before', 'after', 'implements', 'delegates', 'verify', 'fsl',
    ),

    _contextual_keyword: $ => choice(
      $._expr_contextual_keyword,
      'spec', 'use', 'import', 'symmetric', 'type', 'enum', 'struct',
      'const', 'def', 'state', 'init', 'fair', 'action', 'invariant',
      'trans', 'unless', 'until', 'reachable', 'leadsTo', 'scenario',
      'forbidden', 'terminal',
    ),

    _keyword_token: $ => choice(
      $._contextual_keyword,
      '@',
    ),

    _atom_token: $ => choice(
      $.identifier,
      $.number_literal,
      $.string_literal,
      $.operator_or_punct,
    ),

    identifier: _ => /[A-Za-z_][A-Za-z0-9_-]*/,

    number_literal: _ => /[0-9]+(\.[0-9]+)?/,

    string_literal: _ => /"([^"\\]|\\.)*"/,

    operator_or_punct: _ => choice(
      '..', '=>', '->', '~>', '||', '&&', '==', '!=', '<=', '>=',
      ':', ';', ',', '.', '=', '!', '<', '>', '+', '-', '*', '/', '%', '|', '&', '?',
    ),

    comment: _ => token(seq('//', /[^\r\n]*/)),

    block_comment: _ => token(seq(
      '/*',
      /[^*]*\*+([^/*][^*]*\*+)*/,
      '/',
    )),
  },
});
