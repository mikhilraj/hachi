<!--
Product companion template. This file is a scaffold: it carries no fill marker and no app answers.
Copy it to .code-generation-config/product/_blueprints/<target>.md once for every target the
app lists in product/product.toml [targets] active whose stack rules cite a companion (the
macos-app and swift-app targets do, for example). Keep the stack blueprint's section headings
and numbers, so a citation from a stack rule still finds the same heading here. The product
companion is prose: the machine-readable rows live in product/product.toml,
product/features/feature-scope.toml and product/contracts/<target>-*.toml.

Then delete this template copy from product/_blueprints/. A missing companion for a listed
target fails check 12 (manifest) as a dangling prose product path; check 17 does not treat this
scaffold as a fill and does not report it missing.
-->

# Product sections cut from `stack/_blueprints/<target>.md`

Product blueprint. These sections are cut from the target's stack blueprint: this product's
modules, the screens each module owns, the surfaces it injects and the decisions that are product
choices rather than stack facts. The stack file keeps the mechanism; this file keeps the values.

## 2.4 Feature modules and their justification

One row per module the product ships on this target. The module name, the directory and the
feature ids are repeated in `product/product.toml [[modules]]` and, for an SDK or an app with its
own module contract, in `product/contracts/<target>-modules.toml`.

| Module (product name = target name) | Owns (screens) | SDK surfaces it injects | Why a module of its own |
|---|---|---|---|
| | | | |

## 2.4.1 Public surfaces (an SDK target only)

The public protocols the facade exposes, in declaration order, and the module that declares
each one. Mirror the list in `product/contracts/<target>-surfaces.toml [surfaces].list`. Delete
this section when the target has no SDK surface.

## 2.7 App extensions (a target with extension targets only)

One row per extension target, with the Apple protocol, the bundle suffix, the feature it
serves, the product it links and the App Review note. Mirror the row in
`product/contracts/<target>-modules.toml [[extensions]]`. Delete this section when the target has
no extension.

## 3.4 Core objects the target mirrors (an SDK target only)

The objects and members the target mirrors from the SDK contract, in contract order.
Delete this section when the target mirrors no core object.

## 9.1 The feature-scope column

Which `product/features/feature-scope.toml` rows this target builds, which platform cell
carries the answer, and which rows are not possible on this platform. The feature lock is the one
home of the feature ids and their vocabulary; this section explains the column and never restates
it.

## 9a. Product change requests (never applied silently)

The product changes this target needs from the stack, one item each, naming the stack file
and the product file that holds the answer after the change. Delete the section when there is no
request.

## 10. Decisions and assumptions

This target's own decisions, one row each, with the reason. A decided row carries no
marker; a row that is still open cites its ledger row.
