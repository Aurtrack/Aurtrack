/** @type {import('@commitlint/types').UserConfig} */

// 提交标题使用简体中文，结尾不加中英文句号。
// Conventional Commits 依赖 ASCII 的 `type(scope): `，因此该前缀保持英文。
// 改动 type 或 scope 时，同步更新 `.gitmessage`、`AGENTS.md` 与 `CONTRIBUTING.md`。
const noChineseTerminalPunctuation = (parsed) => {
  const subject = parsed.subject ?? '';
  const bad = /[。！？；，]$/.test(subject);
  return [!bad, '标题结尾不要加中文标点（。！？；，）'];
};

export default {
  extends: ['@commitlint/config-conventional'],
  plugins: [
    {
      rules: {
        'subject-no-chinese-punctuation': noChineseTerminalPunctuation,
      },
    },
  ],
  rules: {
    'type-enum': [
      2,
      'always',
      ['feat', 'fix', 'perf', 'refactor', 'docs', 'test', 'build', 'ci', 'chore', 'revert'],
    ],
    'scope-enum': [
      2,
      'always',
      [
        'core',
        'graph',
        'doc',
        'dsp',
        'media',
        'engine',
        'io',
        'host',
        'cmd',
        'runtime',
        'ipc',
        'cli',
        'mcp',
        'ui',
        'desktop',
        'ci',
        'deps',
        'repo',
        'docs',
        'release',
      ],
    ],
    'scope-empty': [2, 'never'],
    'subject-empty': [2, 'never'],
    'subject-case': [0],
    'subject-full-stop': [2, 'never', '.'],
    'subject-no-chinese-punctuation': [2, 'always'],
    'header-max-length': [2, 'always', 60],
    'body-max-line-length': [2, 'always', 100],
  },
};
