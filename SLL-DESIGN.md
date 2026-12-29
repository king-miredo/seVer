# SLL-DESIGN.md - sll language design

sll is the small compiled language that ships with seVer. This file records the
decided sll design. Status and plan steps are in `ROADMAP.md`.

## Goals

- sll is simple, small, and compiled.
- Speed is not a primary goal. sll is the easy language for small seVer
  programs.
- sll is small enough to include in base seVer. Programs compile inside seVer
  with no external toolchain.
- The syntax is close to C and Java. It is not Rust-shaped. sll does not make
  Rust's guarantees.
- The planned BASIC app is the easier path for users who do not want explicit
  error handling.

## Program shape

- A program is one `.sll` source file. v1 has no modules or imports.
- Source and string data are UTF-8.
- The entry point is `void main()` or `void? main()`.
- Functions use C-style declarations, for example:

  ```
  i32 add(i32 a, i32 b) {
      return a + b;
  }
  ```

- There is one function per name. There is no overloading. Definition order
  does not matter.
- Recursion is allowed. The runtime checks the stack limit.
- Local variables need an initializer. Top-level `const` and globals are
  allowed.
- Braces are required for every block.

## Types

`T` means a value type.

| Type | Meaning |
| --- | --- |
| `u8`, `u16`, `u32`, `u64` | Unsigned integers. |
| `i8`, `i16`, `i32`, `i64` | Signed integers. |
| `f8x8` | Signed 16-bit fixed point with 8 fractional bits. |
| `f16x16` | Signed 32-bit fixed point with 16 fractional bits. |
| `f32x32` | Signed 64-bit fixed point with 32 fractional bits. |
| `bool` | `true` or `false`. |
| `void` | No value. |
| `str` | Immutable UTF-8 text. |
| `T[]` | Array of `T`. |
| `T?` | A `T` value or an `Error`. See "Error handling". |
| `void?` | Success with no value or an `Error`. See "Error handling". |

- Integer and fixed-point arithmetic wraps on overflow.
- For fixed-point `*`, the compiler computes the product at twice the bit
  width, then shifts right by the fractional-bit count. For fixed-point `/`,
  it extends the dividend to twice the bit width before the divide.
- Both sides of a binary operator must have the same type. The result has that
  type, except for comparisons, which give a `bool`.
- The logical operators are `!`, `&&`, and `||`. They take `bool` values.
- A literal can convert to a numeric type when the value fits. A fractional
  literal needs a fixed-point target type.
- Use C-style casts for explicit conversion: `(i32)x`.
- There are no implicit conversions between numeric types.

## Strings and arrays

- `str` is immutable UTF-8 text.
- `str` and `T[]` values are reference-counted. The runtime counts references
  and frees the storage when no reference remains.
- `str + str` joins text. `str == str` and `str != str` compare content.
- `str(x)` converts a number to `str`. `len(s)` returns the length of a string.
- `T[]` is mutable, bounds-checked, and shared on assignment, as in Java.
- Array elements are integer, fixed-point, `bool`, or `str` values. This
  excludes `T?` elements, arrays of arrays, and arrays of user records.
- Because of this, reference counting needs no cycle collector.
- `new[n]` creates an array of length `n` and zeroes its elements. `new` is used
  only for arrays.
- The element type of `new[n]` comes from the target type. The target can be a
  declaration, an assignment, a `return`, or a call argument. If the target
  type is not known, it is a compile error.
- `new[n]` has no type of its own. sll has no other type inference.
- Array access is bounds-checked.

## Control flow

- The control statements are `if` / `else if` / `else`, `while`,
  `for (init; cond; step)`, `break`, `continue`, and `return`.
- Every condition has type `bool`. There is no truthiness.
- Compound assignment uses `+=`, `-=`, `*=`, `/=`, and `%=`. `i++` and `i--`
  exist as statements only.
- v1 has no `?:` and no `switch`.

## Error handling

- A `T?` value holds either a `T` or an `Error`. A `void?` value holds either
  success with no value or an `Error`.
- `Error` is a built-in error-code type. `sv::OK` is 0. Failures from seVer
  calls get `sv::` names such as `sv::ERR_NOT_FOUND`. `(Error)code` makes an
  app error code from an integer. `sv::error_text(e)` returns text for an
  error.
- Each `sv::` call is plain (`T` or `void`) or fallible (`T?` or `void?`).
  There is no `sv::last_error()`.
- In a `T?` function, `return x;` returns success. In a `void?` function,
  `return;` returns success. `return fail(e);` returns an error in either.
- A plain `T` converts to a success where a `T?` is expected: declaration,
  assignment, call argument, or return. `fail(e)` fits any `T?` or `void?`
  context.
- `v?` gives the value on success. On an error, it returns that error from the
  current function at once. `?` is allowed only in a function with a `T?` or
  `void?` return type.
- A `void?` value can be stored and tested like a `T?` value. For it, `v?;`
  does nothing on success and returns the error on failure.
- A `T?` or `void?` value has two read-only fields. `.ok` is a `bool` and is
  true on success. `.error` is an `Error` and is `sv::OK` on success. Both
  fields are always safe to read.
- Operators do not apply to `T?` or `void?` values.
- Test a result with `if (v.ok)` or `if (!v.ok)`.
- A call that returns `T?` or `void?` cannot be used as a bare statement.
  Handle the result or use `?`.
- If `void? main()` returns an error, seVer shows `sv::error_text` in an alert
  on the app's window if one exists. With no window, it prints one console
  line. The app exits with a failure code.
- There is no `unwrap` and there are no exceptions.
- A compile error shows a line and a column and produces no output app.
- Program faults stop the app at once. Bad array indices, division by zero,
  negative array sizes, out of memory, and stack overflow are program faults.
- A runtime fault shows an alert on the app's window if one exists. With no
  window, it prints one console line and exits.

## `sv::` API

- `sv::` is a namespace built into the language. It is not a library file.
- `sv::` holds friendly wrappers over seVer syscalls. Names and argument order
  stay close to `sver-sdk` and the C headers.
- Calls that cannot fail return a plain `T` or `void`. Calls that can fail
  return `T?` or `void?`.
- The design includes these calls and names:
  - Windows and controls: `sv::window(title, w, h)`, `sv::label`, `sv::button`,
    `sv::present(win)`.
  - Events: `sv::wait_event(win)`, `sv::event_control()`, `sv::event_key()`,
    `sv::event_x()`, `sv::event_y()`, `sv::EVENT_CLOSE`, `sv::EVENT_PRESS`.
  - Dialogs and files.
  - Time: `sv::clock_ms()`.
  - Errors: `sv::OK`, `sv::ERR_*`, `sv::error_text(e)`.

## Compiler and runtime

- The compiler is a stock Rust app named `sll`. It has a source editor, an
  output area, and a Run action.
- It reads a `.sll` file through file calls.
- It compiles the source to one normal RV32IM app ELF. The ELF holds the
  compiled machine code and an emitted runtime stub.
- The runtime stub provides startup, reference counting, the allocator, bounds
  and fault handlers, and syscall stubs.
- The output app id is the source file name. The compiler writes
  `apps/<id>/manifest` and the app ELF.
- The compiler is a trusted stock app with the `install` permission.
- It starts the built app with `app_launch` and waits for it with `app_wait`.
- seVer needs no external linker or toolchain for sll programs.
- The compiler must fit in the current 256 KiB user area. Built apps use the
  normal app limits.
- If the compiler cannot fit, the choices are a C compiler or a larger user
  area for tools.

## v1 exclusions

- No classes, records, enums, methods, generics, closures, or operator
  overloading.
- No pointers, `null`, raw addresses, exceptions, or threads.
- No modules or imports, floats, `switch`, `?:`, or string byte indexing or
  slicing.
- No arrays of arrays, arrays of `T?`, or arrays of user records.

## Not decided yet

- Exact `sv::` call signatures, window and control handle types, the event
  type, and which calls can fail.
- Operator precedence and short-circuit rules.
- Fixed-point rounding after the wide intermediate.
- The unit of `len(str)`: bytes or characters.
- The range and naming of app error codes.
- Initialization order for top-level globals.
