import { defineConfig } from "vite-plus";

export default defineConfig({
  fmt: {
    ignorePatterns: ["dist/**", "node_modules/**", "src/**"],
  },
  lint: {
    // 同名の .d.ts があっても手書きの .js を検査するため、tsconfig の files に明示する。
    // tsc は rootDirs を使って dist に生成した Wasm の型定義を参照する。
    // ビルド用の Node ESM スクリプトは CI のテストで検証する。
    ignorePatterns: ["dist/**", "node_modules/**", "src/**", "scripts/**"],
    options: {
      typeAware: true,
      typeCheck: true,
      reportUnusedDisableDirectives: "error",
    },
    plugins: ["typescript", "oxc", "unicorn", "import", "promise", "vitest"],
    categories: {
      correctness: "error",
      perf: "error",
      suspicious: "error",
      pedantic: "error",
      restriction: "off",
      style: "error",
    },
    rules: {
      "typescript/no-explicit-any": "error",
      "typescript/no-non-null-assertion": "error",
      "typescript/no-floating-promises": "error",
      "typescript/consistent-type-imports": "error",
      "typescript/consistent-type-exports": "error",
      // 型専用の import と実行時の import を分けても重複扱いしない
      "no-duplicate-imports": ["error", { allowSeparateTypeImports: true }],
      eqeqeq: "error",
      "no-var": "error",
      "no-debugger": "error",
      "no-eval": "error",
      "no-console": "error",

      // このパッケージのスクリプトとテストは、仕様どおりの処理を 1 行 1 文で
      // 書くことを優先する。行数・文数・宣言の結合を強制するルールは無効にする
      "max-lines-per-function": "off",
      "max-statements": "off",
      "one-var": "off",
      // 日本語コメントの先頭は大文字にできない
      "capitalized-comments": "off",
      // オブジェクトのキー順と import 順はフォーマッタに任せる
      "sort-keys": "off",
      "sort-imports": "off",
      // スクリプトと Node.js 用ラッパーでは Node.js の組み込みモジュールを意図的に使う
      "import/no-nodejs-modules": "off",
      // テストは `assert` を直接使う方針のため、Vitest 固有のスタイル規則は無効にする
      "vitest/no-conditional-in-test": "off",
      "vitest/require-top-level-describe": "off",
      "vitest/prefer-expect-assertions": "off",
      "vitest/no-importing-vitest-globals": "off",
      "vitest/prefer-lowercase-title": "off",
      // 数値・三項演算子・関数宣言のスタイルは可読性を優先して選ぶ
      "no-magic-numbers": "off",
      "no-ternary": "off",
      "func-style": "off",
      // 正規表現の名前付きキャプチャや Unicode フラグを常に使う必要はない
      "require-unicode-regexp": "off",
      "prefer-named-capture-group": "off",
      // JSON の null をそのまま扱うため、null の使用を許可する
      "unicorn/no-null": "off",
      "unicorn/prefer-import-meta-properties": "off",
      "unicorn/relative-url-style": "off",
      // 分割代入や continue は、処理の流れが明確になる場合に使う
      "prefer-destructuring": "off",
      "no-continue": "off",
      // 型だけを表すメソッドシグネチャや readonly 引数の強制はしない
      "typescript/method-signature-style": "off",
      "typescript/prefer-readonly-parameter-types": "off",
      "typescript/strict-boolean-expressions": "off",
      // API の JSON スキーマを TypeScript の型で実行時検証する仕組みがないため、
      // テストでは JSON.parse() の結果への型アサーションを許可する
      "typescript/no-unsafe-type-assertion": "off",
      // 既存のテストとサンプルに合わせ、数値区切りは必須にしない
      "unicorn/numeric-separators-style": "off",
    },
  },
});
