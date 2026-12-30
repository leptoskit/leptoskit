//! Zero-allocation streaming Rust lexical scanner for counting `unsafe`
//! constructs (`ExprUnsafe`, `ItemFn`, `ItemImpl`, `ItemTrait`) without
//! building a full `syn::File` AST.
//!
//! Invoked only after [`crate::prefilter::classify_source`] proves that no
//! anti-obfuscation rule can trigger on the file. Returns `None` on any
//! unbalanced delimiter, unclosed comment/string, or deep nesting so callers
//! fall back to `syn::parse_file` with identical error semantics.

const MAX_SCOPE_DEPTH: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
	/// File root, `mod` body, or function/expression block where `unsafe fn`
	/// parses as `syn::ItemFn`.
	Normal,
	/// Direct body of `impl`, `trait`, or `extern { ... }` where `unsafe fn`
	/// parses as an associated or foreign item rather than `syn::ItemFn`.
	Assoc,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Keyword {
	Unsafe,
	Trait,
	Impl,
	Extern,
	Fn,
	Mod,
	Struct,
	Enum,
	Union,
	Const,
	Async,
	Auto,
	Default,
	MacroRules,
	NonMacro,
}

/// Compact 2-byte token representation avoiding `&str` payloads in the enum.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Token {
	Kw(Keyword),
	Ident,
	RawIdent,
	Literal,
	Lifetime,
	Punct(u8),
}

struct ScopeStack {
	items: [ScopeKind; MAX_SCOPE_DEPTH],
	len: usize,
}

impl ScopeStack {
	const fn new() -> Self {
		Self {
			items: [ScopeKind::Normal; MAX_SCOPE_DEPTH],
			len: 1,
		}
	}

	const fn current(&self) -> ScopeKind {
		self.items[self.len - 1]
	}

	fn push(&mut self, kind: ScopeKind) -> bool {
		if self.len >= MAX_SCOPE_DEPTH {
			return false;
		}

		self.items[self.len] = kind;
		self.len += 1;

		true
	}

	fn pop(&mut self) -> bool {
		if self.len <= 1 {
			return false;
		}

		self.len -= 1;

		true
	}
}

/// Counts `unsafe` blocks (`ExprUnsafe`), top-level/nested `unsafe fn` items
/// (`ItemFn`), `unsafe impl` (`ItemImpl`), and `unsafe trait` (`ItemTrait`)
/// using a zero-allocation streaming Rust lexer.
///
/// Returns `None` if the source has unbalanced delimiters, an unclosed comment
/// or literal, or nesting deeper than [`MAX_SCOPE_DEPTH`], signaling the caller
/// to fall back to `syn::parse_file`.
#[must_use]
pub(crate) fn count_unsafe_lexical(source: &str) -> Option<usize> {
	let mut scanner = UnsafeScanner::new(source);
	scanner.scan_all().ok().flatten()
}

struct UnsafeScanner<'a> {
	lexer: Lexer<'a>,
	scopes: ScopeStack,
	pending_brace: ScopeKind,
	group_depth: usize,
	prev_token: Option<Token>,
	count: usize,
}

impl<'a> UnsafeScanner<'a> {
	const fn new(source: &'a str) -> Self {
		Self {
			lexer: Lexer::new(source),
			scopes: ScopeStack::new(),
			pending_brace: ScopeKind::Normal,
			group_depth: 0,
			prev_token: None,
			count: 0,
		}
	}

	fn scan_all(&mut self) -> Result<Option<usize>, ()> {
		while let Some(token) = self.lexer.next_ok()? {
			if self.try_skip_attribute(token)? || self.try_skip_macro(token)? {
				continue;
			}

			self.process_token(token)?;
			self.prev_token = Some(token);
		}

		let balanced = self.scopes.len == 1 && self.group_depth == 0;

		Ok(balanced.then_some(self.count))
	}

	fn try_skip_attribute(&mut self, token: Token) -> Result<bool, ()> {
		if token != Token::Punct(b'#') {
			return Ok(false);
		}

		let mut lookahead = self.lexer;
		let Some(first) = lookahead.next_ok()? else {
			return Ok(false);
		};

		let starts_bracket = first == Token::Punct(b'[')
			|| (first == Token::Punct(b'!') && lookahead.next_ok()? == Some(Token::Punct(b'[')));

		if !starts_bracket {
			return Ok(false);
		}

		lookahead.skip_balanced(b'[', b']')?;
		self.lexer = lookahead;

		Ok(true)
	}

	/// Skips `macro_rules! name { ... }` and `foo!(...)` / `foo![...]` / `foo!{...}`
	/// bodies because `syn::visit` does not descend into opaque macro token trees.
	fn try_skip_macro(&mut self, token: Token) -> Result<bool, ()> {
		if !can_start_macro(token) {
			return Ok(false);
		}

		let mut lookahead = self.lexer;

		if lookahead.next_ok()? != Some(Token::Punct(b'!')) {
			return Ok(false);
		}

		let delim = read_macro_delimiter(&mut lookahead, token == Token::Kw(Keyword::MacroRules))?;
		let Some((open, close)) = delim.and_then(closing_delimiter) else {
			return Ok(false);
		};

		lookahead.skip_balanced(open, close)?;
		self.lexer = lookahead;

		Ok(true)
	}

	fn process_token(&mut self, token: Token) -> Result<(), ()> {
		match token {
			Token::Punct(b'(' | b'[') => self.group_depth += 1,
			Token::Punct(b')' | b']') => {
				self.group_depth = self.group_depth.checked_sub(1).ok_or(())?;
			}
			Token::Punct(b'{') => self.open_brace()?,
			Token::Punct(b'}') => self.close_brace()?,

			Token::Punct(b';' | b'=') if self.group_depth == 0 => {
				self.pending_brace = ScopeKind::Normal;
			}

			Token::Kw(keyword) => self.handle_keyword(keyword)?,
			_ => {}
		}

		Ok(())
	}

	fn open_brace(&mut self) -> Result<(), ()> {
		let inline_block =
			self.group_depth > 0 || self.prev_token == Some(Token::Kw(Keyword::Unsafe));
		let pushed = if inline_block {
			ScopeKind::Normal
		} else {
			let kind = self.pending_brace;
			self.pending_brace = ScopeKind::Normal;
			kind
		};

		self.scopes.push(pushed).then_some(()).ok_or(())
	}

	fn close_brace(&mut self) -> Result<(), ()> {
		if !self.scopes.pop() {
			return Err(());
		}

		if self.group_depth == 0 {
			self.pending_brace = ScopeKind::Normal;
		}

		Ok(())
	}

	/// Tracks item headers that open associated-item scopes (`trait`, `impl`,
	/// `extern { ... }`) versus normal block scopes so `unsafe fn` inside
	/// `impl`/`trait`/`extern` blocks is not miscounted as `syn::ItemFn`.
	fn handle_keyword(&mut self, keyword: Keyword) -> Result<(), ()> {
		if keyword == Keyword::Unsafe {
			return self.classify_unsafe();
		}

		if self.group_depth != 0 {
			return Ok(());
		}

		match keyword {
			Keyword::Trait => self.pending_brace = ScopeKind::Assoc,

			Keyword::Impl if !prev_starts_type_impl(self.prev_token) => {
				self.pending_brace = ScopeKind::Assoc;
			}

			Keyword::Extern if self.extern_opens_block()? => {
				self.pending_brace = ScopeKind::Assoc;
			}

			Keyword::Fn | Keyword::Mod | Keyword::Struct | Keyword::Enum | Keyword::Union => {
				self.pending_brace = ScopeKind::Normal;
			}
			_ => {}
		}

		Ok(())
	}

	fn extern_opens_block(&self) -> Result<bool, ()> {
		let mut lookahead = self.lexer;
		let next = skip_optional_abi(&mut lookahead)?;

		Ok(next == Some(Token::Punct(b'{')))
	}

	/// Classifies the Rust construct introduced by `unsafe`, counting only
	/// `ExprUnsafe`, `ItemImpl`, `ItemTrait`, and normal-scope `ItemFn` to
	/// mirror `AuditabilityVisitor`.
	fn classify_unsafe(&mut self) -> Result<(), ()> {
		let mut lookahead = self.lexer;
		let Some(first) = lookahead.next_ok()? else {
			return Ok(());
		};

		if first == Token::Punct(b'{') {
			self.count += 1;

			return Ok(());
		}

		let head = advance_past_unsafe_modifiers(first, &mut lookahead)?;
		let counted = match head {
			Some(Token::Kw(Keyword::Impl | Keyword::Trait)) => true,

			Some(Token::Kw(Keyword::Fn)) if self.scopes.current() == ScopeKind::Normal => {
				lookahead.next_ok()?.is_some_and(is_ident_like)
			}

			_ => false,
		};

		if counted {
			self.count += 1;
		}

		Ok(())
	}
}

fn read_macro_delimiter(
	lookahead: &mut Lexer<'_>,
	is_macro_rules: bool,
) -> Result<Option<Token>, ()> {
	let Some(token) = lookahead.next_ok()? else {
		return Ok(None);
	};

	if is_macro_rules && is_ident_like(token) {
		return lookahead.next_ok();
	}

	Ok(Some(token))
}

fn skip_optional_abi(lookahead: &mut Lexer<'_>) -> Result<Option<Token>, ()> {
	let token = lookahead.next_ok()?;

	if token == Some(Token::Literal) {
		return lookahead.next_ok();
	}

	Ok(token)
}

fn advance_past_unsafe_modifiers(
	first: Token,
	lookahead: &mut Lexer<'_>,
) -> Result<Option<Token>, ()> {
	let mut next = Some(first);

	while matches!(
		next,
		Some(Token::Kw(
			Keyword::Const | Keyword::Async | Keyword::Auto | Keyword::Default
		))
	) {
		next = lookahead.next_ok()?;
	}

	if next == Some(Token::Kw(Keyword::Extern)) {
		return skip_optional_abi(lookahead);
	}

	Ok(next)
}

const fn can_start_macro(token: Token) -> bool {
	match token {
		Token::Ident | Token::RawIdent => true,
		Token::Kw(kw) => !matches!(kw, Keyword::NonMacro),
		_ => false,
	}
}

const fn is_ident_like(token: Token) -> bool {
	matches!(token, Token::Ident | Token::RawIdent | Token::Kw(_))
}

const fn prev_starts_type_impl(prev: Option<Token>) -> bool {
	matches!(
		prev,
		Some(Token::Punct(
			b':' | b'>' | b'(' | b',' | b'<' | b'+' | b'=' | b'&' | b'['
		))
	)
}

const fn closing_delimiter(token: Token) -> Option<(u8, u8)> {
	match token {
		Token::Punct(b'{') => Some((b'{', b'}')),
		Token::Punct(b'(') => Some((b'(', b')')),
		Token::Punct(b'[') => Some((b'[', b']')),
		_ => None,
	}
}

fn classify_ident(word: &str) -> Token {
	match word {
		"unsafe" => Token::Kw(Keyword::Unsafe),
		"trait" => Token::Kw(Keyword::Trait),
		"impl" => Token::Kw(Keyword::Impl),
		"extern" => Token::Kw(Keyword::Extern),
		"fn" => Token::Kw(Keyword::Fn),
		"mod" => Token::Kw(Keyword::Mod),
		"struct" => Token::Kw(Keyword::Struct),
		"enum" => Token::Kw(Keyword::Enum),
		"union" => Token::Kw(Keyword::Union),
		"const" => Token::Kw(Keyword::Const),
		"async" => Token::Kw(Keyword::Async),
		"auto" => Token::Kw(Keyword::Auto),
		"default" => Token::Kw(Keyword::Default),
		"macro_rules" => Token::Kw(Keyword::MacroRules),
		"if" | "while" | "match" | "return" | "break" | "else" | "in" | "yield" | "let"
		| "where" => Token::Kw(Keyword::NonMacro),
		_ => Token::Ident,
	}
}

#[derive(Clone, Copy)]
struct Lexer<'a> {
	source: &'a str,
	bytes: &'a [u8],
	pos: usize,
}

impl<'a> Lexer<'a> {
	const fn new(source: &'a str) -> Self {
		Self {
			source,
			bytes: source.as_bytes(),
			pos: 0,
		}
	}

	fn skip_balanced(&mut self, open: u8, close: u8) -> Result<(), ()> {
		let mut depth = 1usize;

		while depth > 0 {
			let token = self.next_ok()?.ok_or(())?;

			if token == Token::Punct(open) {
				depth += 1;
				continue;
			}

			if token == Token::Punct(close) {
				depth -= 1;
			}
		}

		Ok(())
	}

	fn next_ok(&mut self) -> Result<Option<Token>, ()> {
		if !self.skip_ws_and_comments() {
			return Err(());
		}

		if self.pos >= self.bytes.len() {
			return Ok(None);
		}

		let byte = self.bytes[self.pos];

		if let Some(res) = self.try_lex_string_or_char(byte) {
			return res.map(Some);
		}

		if let Some(token) = self.try_lex_ident(byte) {
			return Ok(Some(token));
		}

		self.pos += 1;

		Ok(Some(Token::Punct(byte)))
	}

	/// Advances past ASCII whitespace, `//` line comments, and arbitrarily
	/// nested `/* ... */` block comments, returning `false` on unclosed blocks.
	fn skip_ws_and_comments(&mut self) -> bool {
		while self.pos < self.bytes.len() {
			let byte = self.bytes[self.pos];

			if byte.is_ascii_whitespace() {
				self.pos += 1;
				continue;
			}

			if byte != b'/' {
				break;
			}

			match self.try_skip_comment() {
				CommentStep::Skipped => {}
				CommentStep::Unclosed => return false,
				CommentStep::NotComment => break,
			}
		}

		true
	}

	fn try_skip_comment(&mut self) -> CommentStep {
		let Some(&next) = self.bytes.get(self.pos + 1) else {
			return CommentStep::NotComment;
		};

		if next == b'/' {
			self.skip_line_comment();
			return CommentStep::Skipped;
		}

		if next != b'*' {
			return CommentStep::NotComment;
		}

		if self.skip_block_comment() {
			return CommentStep::Skipped;
		}

		CommentStep::Unclosed
	}

	fn skip_line_comment(&mut self) {
		self.pos += 2;

		if let Some(rel) = self.source[self.pos..].find('\n') {
			self.pos += rel + 1;
		} else {
			self.pos = self.bytes.len();
		}
	}

	fn skip_block_comment(&mut self) -> bool {
		self.pos += 2;
		let mut depth = 1usize;

		while self.pos + 1 < self.bytes.len() && depth > 0 {
			match (self.bytes[self.pos], self.bytes[self.pos + 1]) {
				(b'/', b'*') => {
					depth += 1;
					self.pos += 2;
				}
				(b'*', b'/') => {
					depth -= 1;
					self.pos += 2;
				}
				_ => self.pos += 1,
			}
		}

		depth == 0
	}

	fn try_lex_string_or_char(&mut self, byte: u8) -> Option<Result<Token, ()>> {
		match byte {
			b'"' => Some(self.lex_quoted(b'"')),
			b'\'' => Some(self.lex_char_or_lifetime()),
			b'r' => self
				.try_lex_raw_string(1)
				.or_else(|| self.try_lex_raw_ident()),
			b'b' | b'c' => self.try_lex_prefixed_literal(byte),
			_ => None,
		}
	}

	fn try_lex_prefixed_literal(&mut self, prefix: u8) -> Option<Result<Token, ()>> {
		let next = *self.bytes.get(self.pos + 1)?;

		match next {
			b'"' => {
				self.pos += 1;
				Some(self.lex_quoted(b'"'))
			}

			b'\'' if prefix == b'b' => {
				self.pos += 1;
				Some(self.lex_quoted(b'\''))
			}
			b'r' => self.try_lex_raw_string(2),
			_ => None,
		}
	}

	fn try_lex_raw_string(&mut self, prefix_len: usize) -> Option<Result<Token, ()>> {
		let mut idx = self.pos + prefix_len;
		let mut hashes = 0usize;

		while idx < self.bytes.len() && self.bytes[idx] == b'#' {
			hashes += 1;
			idx += 1;
		}

		if self.bytes.get(idx) != Some(&b'"') {
			return None;
		}

		self.pos = idx + 1;

		Some(self.finish_raw_string(hashes))
	}

	fn finish_raw_string(&mut self, hashes: usize) -> Result<Token, ()> {
		while let Some(rel) = self.source[self.pos..].find('"') {
			let quote_end = self.pos + rel + 1;

			if self.has_trailing_hashes(quote_end, hashes) {
				self.pos = quote_end + hashes;

				return Ok(Token::Literal);
			}

			self.pos = quote_end;
		}

		Err(())
	}

	fn has_trailing_hashes(&self, start: usize, count: usize) -> bool {
		self.bytes
			.get(start..start + count)
			.is_some_and(|slice| slice.iter().all(|&byte| byte == b'#'))
	}

	fn try_lex_raw_ident(&mut self) -> Option<Result<Token, ()>> {
		if self.bytes.get(self.pos + 1) != Some(&b'#') {
			return None;
		}

		let start = self.pos + 2;
		let first = *self.bytes.get(start)?;

		if !is_ident_start(first) {
			return None;
		}

		self.pos = start + 1;
		self.advance_ident_tail();

		Some(Ok(Token::RawIdent))
	}

	fn lex_quoted(&mut self, quote: u8) -> Result<Token, ()> {
		self.pos += 1;

		while self.pos < self.bytes.len() {
			let byte = self.bytes[self.pos];

			if byte == b'\\' {
				self.step_escape()?;
				continue;
			}

			self.pos += 1;

			if byte == quote {
				return Ok(Token::Literal);
			}
		}

		Err(())
	}

	fn step_escape(&mut self) -> Result<(), ()> {
		let escaped = *self.bytes.get(self.pos + 1).ok_or(())?;

		if !escaped.is_ascii() {
			return Err(());
		}

		self.pos += 2;

		Ok(())
	}

	fn lex_char_or_lifetime(&mut self) -> Result<Token, ()> {
		if self.bytes.get(self.pos + 1) == Some(&b'\\') {
			return self.lex_quoted(b'\'');
		}

		if let Some(after_quote) = self.single_char_literal_end() {
			self.pos = after_quote;

			return Ok(Token::Literal);
		}

		self.pos += 1;
		self.advance_ident_tail();

		Ok(Token::Lifetime)
	}

	fn single_char_literal_end(&self) -> Option<usize> {
		let scalar = self.source[self.pos + 1..].chars().next()?;
		let quote_pos = self.pos + 1 + scalar.len_utf8();

		(self.bytes.get(quote_pos) == Some(&b'\'')).then_some(quote_pos + 1)
	}

	fn try_lex_ident(&mut self, byte: u8) -> Option<Token> {
		if !is_ident_start(byte) {
			return None;
		}

		let start = self.pos;
		self.pos += 1;
		self.advance_ident_tail();

		Some(classify_ident(&self.source[start..self.pos]))
	}

	fn advance_ident_tail(&mut self) {
		while self.pos < self.bytes.len() && is_ident_continue(self.bytes[self.pos]) {
			self.pos += 1;
		}
	}
}

enum CommentStep {
	Skipped,
	Unclosed,
	NotComment,
}

const fn is_ident_start(byte: u8) -> bool {
	byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80
}

const fn is_ident_continue(byte: u8) -> bool {
	byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}
