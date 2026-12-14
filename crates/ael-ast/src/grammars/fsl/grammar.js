/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

// Tree-sitter grammar for FSL (Formal Specification Language, editions 4 and 5).
// Covers kernel specs, compose, refinement, domain, requirements, business,
// dbsystem, and machine blocks, plus comments, annotations, declarations, and
// relative file imports (`from "..."`).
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
      field('name', $.identifier),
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
        'dbsystem',
        'machine',
      )),
      field('name', $.identifier),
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
      field('target', $.identifier),
      optional(seq('as', field('alias', $.identifier))),
      'from',
      field('path', $.string_literal),
    ),

    // generic import form: `import "foo.fsl"` or `import Foo from "foo.fsl"`
    import_declaration: $ => seq(
      'import',
      optional(seq(field('target', $.identifier), 'from')),
      field('path', $.string_literal),
    ),

    // inline refinement / delegation / before-after seams:
    // `implements ExpenseToBe from "1_business.fsl" { }`
    seam_declaration: $ => prec.right(seq(
      field('keyword', choice('implements', 'delegates', 'before', 'after')),
      field('target', $.identifier),
      'from',
      field('path', $.string_literal),
      optional(field('body', $.block)),
    )),

    type_declaration: $ => prec.right(seq(
      optional('symmetric'),
      'type',
      field('name', $.identifier),
      '=',
      repeat1($._non_brace_token),
    )),

    enum_declaration: $ => seq(
      optional('symmetric'),
      'enum',
      field('name', $.identifier),
      field('body', $.block),
    ),

    struct_declaration: $ => seq(
      field('keyword', choice('struct', 'record')),
      field('name', $.identifier),
      field('body', $.block),
    ),

    const_declaration: $ => prec.right(seq(
      'const',
      field('name', $.identifier),
      '=',
      repeat1($._non_brace_token),
    )),

    def_declaration: $ => prec.right(seq(
      'def',
      field('name', $.identifier),
      optional($.paren_group),
      '=',
      repeat1($._non_brace_token),
    )),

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

    state_field: $ => seq(
      field('name', $.identifier),
      ':',
      field('type', $.state_field_value),
    ),

    state_field_value: $ => prec.right(repeat1($._state_type_token)),

    _state_type_token: $ => choice(
      $.identifier,
      $.number_literal,
      $.string_literal,
      $.paren_group,
      $.bracket_group,
      $.angle_group,
      '..',
      '=',
      '->',
      '=>',
      '.',
      '-',
      '+',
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
      field('name', $.identifier),
      optional($.paren_group),
      optional(choice(
        prec.right(seq('=', repeat1($._non_brace_token), optional(field('body', $.block)))),
        prec.right(seq('->', repeat1($._non_brace_token))),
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
      field('name', $.identifier),
      optional($.string_literal),
      field('body', $.block),
    ),

    terminal_declaration: $ => seq(
      'terminal',
      field('body', $.block),
    ),

    entity_declaration: $ => prec.right(seq(
      field('keyword', choice('entity', 'actor', 'number', 'error')),
      field('name', $.identifier),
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
      field('name', $.identifier),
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
      field('name', $.identifier),
      optional($.string_literal),
      optional($.paren_group),
      optional(field('body', $.block)),
    )),

    _fallback_item: $ => choice(
      $.block,
      $._non_brace_token,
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

    _keyword_token: _ => choice(
      'fsl', 'spec', 'compose', 'refinement', 'domain', 'requirements',
      'business', 'dbsystem', 'machine', 'verify', 'use', 'as', 'from',
      'import', 'implements', 'delegates', 'before', 'after', 'symmetric',
      'type', 'enum', 'struct', 'record', 'const', 'def', 'state', 'init',
      'fair', 'action', 'invariant', 'trans', 'unless', 'until', 'reachable',
      'leadsTo', 'scenario', 'forbidden', 'terminal', 'entity', 'actor',
      'number', 'error', 'aggregate', 'effect', 'saga', 'database', 'table',
      'environment', 'artifact', 'command', 'event', 'decide', 'evolve',
      'step', 'rule', 'policy', 'goal', 'measure', 'concept', 'process',
      'migration', 'resource', '@',
    ),

    _angle_token: $ => choice(
      $.angle_group,
      $.paren_group,
      $.bracket_group,
      $.identifier,
      $.number_literal,
      $.string_literal,
      ',',
      '..',
      '.',
      ':',
      '-',
    ),

    _non_brace_token: $ => choice(
      $.paren_group,
      $.bracket_group,
      $._atom_token,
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
