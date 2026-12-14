; Haskell symbol and import extraction query.

(header
  module: (module) @module_name) @header

(import
  module: (module) @import_module) @import

(signature) @signature

(function
  name: (_) @name) @function

(bind
  name: (_) @name) @bind

(data_type
  name: (_) @name) @data_type

(newtype
  name: (_) @name) @newtype

(type_synonym
  name: (_) @name) @type_synonym

(data_family
  name: (_) @name) @data_family

(type_family
  name: (_) @name) @type_family

(class
  name: (_) @name) @class

(instance
  name: (_) @name) @instance

(foreign_import) @foreign_import

(pattern_synonym) @pattern_synonym
