; FSL (Formal Specification Language) symbol and import extraction query.

(spec_declaration
  name: (identifier) @name) @spec

(container_declaration
  name: (identifier) @name) @container

(type_declaration
  name: (identifier) @name) @type_alias

(enum_declaration
  name: (identifier) @name) @enum

(struct_declaration
  name: (identifier) @name) @struct

(const_declaration
  name: (identifier) @name) @const

(def_declaration
  name: (identifier) @name) @def

(state_field
  name: (identifier) @name) @state_field

(init_declaration) @init

(action_declaration
  name: (identifier) @name) @action

(property_declaration
  name: (identifier) @name) @property

(entity_declaration
  name: (identifier) @name) @entity

(domain_item_declaration
  name: (identifier) @name) @domain_item

(use_declaration
  path: (string_literal) @path) @import

(import_declaration
  path: (string_literal) @path) @import

(seam_declaration
  path: (string_literal) @path) @import
