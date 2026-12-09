# frozen_string_literal: true

# The YAML half of scripts/check-action-pins.sh, which says what it checks.
#
#   usage: ruby scripts/check-action-pins.rb <workflow>...
#
# Stdlib only (Psych, over libyaml); Ruby 2.6 or newer.
begin
  require 'psych'
rescue LoadError => e
  # Fail closed with 2, not Ruby's 1 for an uncaught error: 1 means unpinned.
  warn "error: cannot load Ruby's Psych (YAML) library: #{e.message}"
  exit 2
end

PINNED = %r{\A[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-f]{40}\z}.freeze
STR_TAGS = [nil, '!', 'tag:yaml.org,2002:str'].freeze
# Line breaks other than LF and CRLF. YAML parsers differ on them (libyaml
# breaks on all four), so a block-scalar line could hide a step.
BREAKS = /\r(?!\n)|[\u0085\u2028\u2029]/.freeze
ENCODING = 'an encoding this does not read (save the file as UTF-8)'
SHAPE = 'a shape this does not read'
# An anchor or alias, and a tag: names every YAML parser ends at the same
# place. libyaml ends a name at the first other character (`&a?x`, `*a:x`)
# and keeps `,` and `]` in a tag (before 0.2.5 in every tag, from 0.2.5 in
# a verbatim `!<...>` one: libyaml commit f41d360, PR #179), where other
# parsers read on, so the text after it could be a value to one and part
# of a name to another.
ANCHOR = /\A[&*][A-Za-z0-9_-]+(?=[\s,\]}]|\z)/.freeze
TAG = %r{\A!(?:!|[A-Za-z0-9-]+!)?[A-Za-z0-9_./-]*(?=\s|\z)}.freeze

# A file this does not read: exit 2.
class Unread < StandardError
  attr_reader :line

  def initialize(line, message)
    super(message)
    @line = line
  end
end

# Whether a plain scalar resolves to a string, as YAML's core schema reads
# it (not null, a bool, a number or a date).
def string?(text)
  Psych::ScalarScanner.new(Psych::ClassLoader::Restricted.new([], [])).tokenize(text).is_a?(String)
rescue Psych::DisallowedClass
  false
end

# Reads one workflow file; each unpinned `uses` value goes to `unpinned` as
# [line, value]. Returns the number of `uses` values read.
class Workflow
  def initialize(path, unpinned)
    @path = path
    @unpinned = unpinned
    @anchors = {}
    @count = 0
  end

  def check
    source = text
    @lines = source.split("\n")
    root = parse(source)
    raise Unread.new(nil, "the top level is not a mapping, #{SHAPE}") unless root.is_a?(Psych::Nodes::Mapping)

    walk(root)
    @count
  rescue SystemStackError
    raise Unread.new(nil, "nested too deep, #{SHAPE}")
  end

  private

  def text
    bytes = File.binread(@path)
    if bytes.start_with?("\xFF\xFE".b, "\xFE\xFF".b, "\x00\x00\xFE\xFF".b) || bytes.include?("\x00")
      raise Unread.new(nil, "a NUL byte or a UTF-16 or UTF-32 byte-order mark, #{ENCODING}")
    end

    text = bytes.force_encoding(Encoding::UTF_8)
    raise Unread.new(nil, "not UTF-8, #{ENCODING}") unless text.valid_encoding?

    # YAML allows a byte-order mark at a document's start; read one at the
    # file's start only.
    text = text.delete_prefix("\uFEFF")
    if (at = text.index("\uFEFF"))
      raise Unread.new(line_at(text, at), "a byte-order mark (U+FEFF) after the file's start, #{SHAPE}")
    end
    if (match = BREAKS.match(text))
      raise Unread.new(line_at(text, match.begin(0)),
                       "a line break inside a line (CR, NEL, LS or PS), #{SHAPE} (end each line with LF or CRLF)")
    end
    text
  end

  def line_at(text, offset)
    text[0, offset].count("\n") + 1
  end

  def parse(text)
    docs = Psych.parse_stream(text, filename: @path).children
    raise Unread.new(nil, "#{docs.size} YAML documents, #{SHAPE} (a workflow is one)") unless docs.size == 1

    docs[0].root
  rescue Psych::SyntaxError => e
    raise Unread.new(e.line, "a YAML syntax error, #{SHAPE}: #{e.problem} #{e.context}".rstrip)
  end

  def line(node)
    node.start_line + 1
  end

  # Visits every node in document order, recording anchors as it goes, and
  # reads the value of every `uses` key in every mapping, whatever its
  # place: so no structure can hide one.
  def walk(node)
    properties(node)
    return resolve(node) if node.is_a?(Psych::Nodes::Alias)

    @anchors[node.anchor] = node if node.anchor

    if node.is_a?(Psych::Nodes::Mapping)
      node.children.each_slice(2) do |key, value|
        walk(key)
        uses = key?(resolve(key))
        walk(value)
        read_uses(value) if uses
      end
    else
      (node.children || []).each { |child| walk(child) }
    end
  end

  # Reads a node's anchor, tag or alias in the text where the node starts.
  def properties(node)
    count = node.is_a?(Psych::Nodes::Alias) ? 1 : [node.anchor, node.tag].compact.size
    rest = (@lines[node.start_line] || '')[node.start_column..] || ''
    count.times do
      match = ANCHOR.match(rest.lstrip) || TAG.match(rest.lstrip)
      unless match
        raise Unread.new(line(node), "an anchor, alias or tag in #{SHAPE} (write a name of letters, digits, " \
                                     '`_` and `-`, then a blank; tags `!!<name>` or `!<name>`)')
      end
      rest = match.post_match
    end
  end

  # The node an alias names: the latest anchor of that name before it.
  def resolve(node)
    return node unless node.is_a?(Psych::Nodes::Alias)

    @anchors.fetch(node.anchor) do
      raise Unread.new(line(node), "an alias to no anchor before it (`*#{node.anchor}`), #{SHAPE}")
    end
  end

  # Whether a mapping key is `uses`, however it is spelled.
  def key?(key)
    unless key.is_a?(Psych::Nodes::Scalar) && STR_TAGS.include?(key.tag)
      raise Unread.new(line(key), "a key that is not a string, #{SHAPE}")
    end

    key.value == 'uses'
  end

  def read_uses(node)
    value = resolve(node)
    unless value.is_a?(Psych::Nodes::Scalar) && STR_TAGS.include?(value.tag) &&
           (value.style != Psych::Nodes::Scalar::PLAIN || value.tag || string?(value.value))
      raise Unread.new(line(node), "a `uses` value that is not a string, #{SHAPE}")
    end

    @count += 1
    text = value.value
    @unpinned << [line(node), text] unless text.start_with?('./') || PINNED.match?(text)
  end
end

unpinned = 0
unparsed = 0
count = 0
ARGV.each do |path|
  found = []
  begin
    count += Workflow.new(path, found).check
  rescue SystemCallError, IOError
    warn "error: cannot read #{path}"
    unparsed = 1
    next
  rescue Unread => e
    warn "error: #{[path, e.line].compact.join(':')}: #{e.message}"
    unparsed = 1
    next
  rescue StandardError => e
    # Fail closed: Ruby's own exit code for an uncaught error is 1.
    warn "error: #{path}: #{e.class}: #{e.message}"
    unparsed = 1
    next
  end
  found.each do |line, text|
    warn "error: #{path}:#{line}: `#{text}` is not pinned to a full commit SHA (write `<action>@<40-hex sha> # <tag>`)"
    unpinned = 1
  end
end

exit 2 if unparsed == 1
exit 1 if unpinned == 1
puts "all #{count} uses: lines in #{ARGV.size} workflow files are pinned to a commit SHA"
