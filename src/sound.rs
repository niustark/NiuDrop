//! 传输完成提示音：纯程序生成（内嵌 PCM 采样表 -> 运行时拼出 WAV -> PlaySoundW 播放）

use base64::engine::general_purpose::STANDARD;
use base64::Engine;

/// 原始提示音的 8 位无符号单声道 PCM 采样（22050Hz，替代外部 wav 文件）
const PCM_B64: &str = concat!(
    "hIJ5fISEeX19f3uDfHh+e3yKgnN9f3l5f355hH51eYOGfHR7f3x8g3p8eYKAe3x8fX14fn2Efnh3f3x+fnl/hHx7eX1+fn5+fnp9",
    "fXl7f314gH57fn59dn1+fn5+fHp+fn19gHx8fH5+fnp6f3x8fn58fXp/c3+Mg2d8f4qBW36OlVKBlYdNgXaOlH03pI53e3iSj0WK",
    "cXSPpm6XZHlze4F7eXGJlkKZp0K7UXCLaGejdIKeXorGXVlVhIyRU4OXg4ONa4Nibn+IiHqJcm93hoh9hWaCe3uleWeIgn6Ag3Z+",
    "io18ZoKRhX55fnyLfYSIgISAeXyDe3qAh4h8j2qlbTy2nmeAi3Bb1q0/foCMiH94anHHX2+BfpmEW1ylhniegT+MhH9+e4WMeFyY",
    "imWFfGJ/molwkIVefX9IrYV8gG11hG2Gmn9xWY6GcJKlYXWBf2iLk2h1l4Jhh4N7gm5mjZWGeHVwg45ydn+LiXl2goVzfoV5fHt7",
    "gIiIfnt2fXNvjYp8jHh5e3R8gX19f4qBfX9+eXx7eYCIgH1+gnp/c3OBfn6GfX2DfX59fXR3gYh8gn9/dXx+eH+Ef3+CfIB6eH+A",
    "fX6Cgn58f4B+enp+fn2HhXx5fn5+fnl/fYODf4F7fH16gH6ChHt8g395fX+AgH1/g4J+eH+BgX58e4WCgYB/eX5/foKAe4GAhYJ6",
    "e4J7eoWCfYCAgHx+gX5+gn2Ag3eBg3p8hIF9f4J+fH+Bf3x8goR7fICAfnx+gH6CgHp8hYB+gXx+gIB+fYKAfoF6fYF8foCAfoB/",
    "fX2Ae4F3g3aGgXiAeX6BeH92hoZ0fnx+f3p6fn5+fn12fX5+fnx+fnx5gnuCgHWBfIdlkHh5fXqIboR/eHt6fod2eXx+enl9hnVm",
    "k5RXnUCSrypn0J8UfY5l6RdB7XaDRHWUfoRQhW+HokuGdYWJaGqIg392eYB7fHuKbXOga1OniFmAmWF+iHV8gnh/jGSHgX1+en1z",
    "kXF2i3N9gX9xgYd0gXd9iH13gIB3goF9dIaCd4h8e3x+fYJ9c4qAf3V+i4B3f36AiHN/f4GBeIGBen+BfXeKfnp+gIR9fn6AgH58",
    "gXyDfXiEeoF+fn6BfHyAfYd7e4V+fn6CgH2AgH5/f3qCgoB6foN+gXx6hnqBfH6Fd4CCfn6AgH6AfnyDfXqBfIN/en99f319fn5+",
    "e32Df3t9f319fYR9e3t9gX1/fX+AeYB+e39/gXiCe32FdH2DhHR5iXiHdHmIfn97fYF8gnt+fXqIeH1/fIR9cYiDdn2CfIF9dYmC",
    "eYV5foeAd36Fe36Cfn99fX+AeIGBf3eFgn1+gIF3g36Agn56gYF/eoCCgHeCgn1+gIB+gH6AfnyAgIB+foN+fH+BfH6CgH5+e4KE",
    "eX+Bf3h+h3uAf3+Efnp8g36BfX1+gHd+gH2AeId5eYd7fHx8fHx9hHl5gYZ8dnuAeXmAfX12fYRyfXyCgHx4eYGMeW+EgH9xiXV9",
    "f32AcIB9gnJ5g4J+dn1/d4V6gHKCeICAd4V8c3uOd3xolXZxhnSAeIGHZ4F/f3t2g4F4fX96fXyBeH18e39/gX18fH5/eHuGfn9+",
    "d3+GeH2Jb4SFfXl2hoV3foB+gH5/fX2BhHlyjniDc35/hnh+en6De3R9gIV1fHuKeW6EfnqDd4JxiX5ojX15gYBwgH+CfGx6kXR3",
    "l2BvoHxngZF4foN7eodzdnx7i31yfImCcHB8inCJh39mgIJsh35/cYiBaoaDenCRdHx9gYN1h3l7f36Be4V+eoJ6f4B9hIB8e4KE",
    "gXOJc3+PeIBwnm2FcoN/fZZtf3aXdneFg3WIdn6bYI+LbWaTjnV6fZ1+ZoGsdn1xh39dkoWDent7l31qg5BydJl1dYKFdmySeYCF",
    "dYOBgnCBf4eAfIKBgmmAgX96kn6Gfntphnt0k4KPjFaTf5qBej5+j8NQjcBse2VIh6tmi46RjVOfezCmkCTsbn9lg4eQLpCXTOdQ",
    "jqZmZnKDoVeAUbKGen5ksYZhRM/MWACT/FV5eHOSrHiSgkFwlSLGany8zSZKmWVchnR61WOVSYOLgzM9vI6hdmqCkWtIgoWIhHCi",
    "Q32EYqKIMod5nXCmhGWCaWF9d6mHf3JwgoN0coRklHmGjGx+gIF1hH1kfnKSlYNwbYRmdqZoeMoxdsFh5TGxOmXHdXd3pppKXrBK",
    "yDDKZyO8p0WBd5m3Ool/rAGtbr1lO5x6oXRbdp1iyEJ2eJHOYD1pt65ERaV/yThD1V6OrUp3abCcVUSUxnlZdpxmgYCDXXGdpGpv",
    "f1xql8R6OFuhX4m0kzdrisYaz31Cg5tqIJO8ghVm6n4OspJriivfWrkSt5V9cmujPoZw4xCLX908UqN/ugawapYnrslWTXfBProc",
    "uo1bXNklkmvfhxeRtFlyb758Uo6TgHQ/2586W7GFbH+Vo1xVrZ14Nq63WWyhfkexd5tyQtR6fm9h13xfaqiCcXSEoFGClIBoe6tf",
    "c3GyXnOFj5c+hZx7el6ckntieJx7XYKXiGF9rW54ZJ+YNJqmbmh9snZphahZc4OOhFiWpWV5daBucI1kn1mff3J8mIVjgYWVe1x7",
    "k3+AfXCQd4qEcn6CiIBwf5iBYIZ2mIBgkJNrapCVfmqJf39qj5tvao+BhV2Dk3p0gIhogoV/f2aDf3uHeniAcXhxmGduknmSR457",
    "cXCSjmB0jX1teHKacGqKfXZ+i216eI1xfHaDhH1wcZ5wbHmGgXGBhYVcinuCfHmHh2p+f4GEbnmDg2yNenODfoJydpJoh3N+hX5z",
    "fYh6fnx/f26KfXuEbYR/gHF8hIN5c3eDhH5wiH51hXp3h3iHeXeAf3uHgXSDcoZ+e4d6f3iJcYGFg3V7i3yFdXqJgXiJcI6CfIGC",
    "e4OCb4l7hHqEgYB3goV7inOIg3WFh359f4Z7gH+Dg3eHg3qCfYSAfHmLfYJygoWBcIOSe3x+iHx9fJNycoGAf318iXV3f4J5c4l5",
    "j3B1kGqHcop8dH5/c36AfHp2fHuKZ396intsg3t+c4WAent5fn1xg359boKLan2Cgnl7fYZ7doZ8gHl+g3p0i4F3dYCFgXxyhYJ3",
    "foB/en6AgoB8foN7iG+GfoCAfYGDfX+AfYSBdYGCgnx4g4B/d4WCfnp7hoF8hnaGfIOBfYGBfIN+gIV/d4eFfH1/hHt7hIGBgniB",
    "g36If3p8foODgHyChH2FeYOGdYp+fIR3jnt+g3qLenOFhH1+e4SCfneDfYKCeXuJfX56g4Z0foJ9gHx8f3qBd4F+eH+CcHx/f3p6",
    "fICGcnSCjnB7e4GDeIV7c3mIf3htfop5fXh9g3J8fn58d3x7f317fXx3gXV6fn57dHiGfmmAfINze3qGcXqAe4Jyf392c4N/e3V7",
    "iXR7e4R0fH57e399fXd7gnd/coJ9fnN7hHp8fn92e39/e3x3gH17gHSCfXp9eoF/dYGBd35+e32Ge3l7fox3eIaBe3qAf4Z7fIB+",
    "gIF7eoGCg3d+goR5g3eAhn6Ee4F6f4CFfnh+hoF4hH2Fd36DfnmHfHx5hodzfH+Od3t7gYN+eYR/hHqChHaCgYV8fYOBf4F+gIOA",
    "g3yCfX9/gISCgXeCgX+BgYF+hHqEf3+Bf4GCeIOIe3uBhYF6gYWDfXuBgIWAgH5+goV/e4CEgHp5h4KAeIF/eoF9h3l8gICAgICA",
    "fHyIeIB5e4Z9d4CAgHh4hHh6g358eH2Adn9+fH19eX18fH2Ce3x3g4RvfnqIeXCChHhxgYB8dXx+fnV/fHt2fIB3e32AenZ9fHp8",
    "eYNzen5+end+fn1yeX5+fnd9doB2e397dHx9fX18gHpzf356dYGGcnWBhnZ5f4B5dIOBenWChXV9fIN9coJ+fHx8fn94fnl9fH6A",
    "fHp/e317e31/eXt9f3h7f4RyeYB/e3aEfXV5fYV6c4OFd3iBfnx6gIF1eYaCd3eCgn5yhIF8fn6DeoF+gH5+gIJ+fnyAgIB+fnyA",
    "gIB+fn+Bhnt5h32AfH6FfHp/gX5+foF8f4F6gH+Ffn6BgIGBgX+Bf4GBfX+Dfoh9eYKBgYF+goJ/hH6IgYF/gYh/gYGCf4SAgH6C",
    "hH+CgIKDf31/gYCFfn9/f4GBeoaAfoGBfoGDf356g4B+e4SDgnh4h3+AeYR/fYR+fnmFgn53hIR7fn6CgH6AgHuFfnyAgH58f39+",
    "e4d8fH6Cgn5/fYB7gH1+e4J+eYF5g3p8eoF+en53gHl7f314gX94eoGBeXZ/g3Z/enx+f3t5fX9/dn57eoN+fXZ9foR2d4B7fXuA",
    "dn1+fnx7e399dn9/fXh8gIF0fnt7fneAfnd+fHmAd357e352f399e3l+e3qDfHh6gX17d3mDe4F7d3x5fn55e39/eXl+e399fnd5",
    "f399dn98gXaAen16gIB9d3mDeXZ8hoJ1fH5+fH99eXt+eX1/fXZ9f3x9eIF6fHx+fn59eH16g39ye4F8fXp/f3h9en96gX13fnt/",
    "fH58gX14eoF+eYB7f39/fXt7gX5+gH5+gICAfYN/eIJ8foCAgn94fYGAgH6Afn98gXx+foKAfoF6gXuEf4B8foB9goGAfnx/f3x+",
    "gIJ9foCAgHx+fYSBfX9/f4R5gX58gIJ+fICAfoCCfn58gYF8foCAfH5+goB9gIB8gX58goB9gH9/gn2FeX6AgIB5hX2Af4KAfoB+",
    "gH+Ee4CAfoCBen6HfXx9hIJ+fICCf32CgH5+goB9gICAf3qBgX96gX6AfnuFfn99fYF+foF8fIOAfH6Cgn2Afn6DeYCCfoB5hIJ9",
    "foCAfoCAfnuEgH57goCAfn6AgHx+gIB+eoCHfnh/g4B/d4KEfX+AgH59fYB8fH6BdH2BfH14f358fIB+fXt5gHZ9f399d3mCenp8",
    "gIF2fXyCdn59eX1+fnx8fn5+fn17e3qDfn94e39/enx+fn92f35+enx/fXl6gX5+fHx/e3t9fXh8g3p4f36AfHx+fHp8fn59eH1/",
    "fXl5f3x/fH15eIF+fnp6gIF6eH6AfX99gHl8g3d+f3+CeHWFf31/f3t8fn58enx/f3h7f358en19eX19fHx+gXh7e31+fn56fH99",
    "dn2Be35+fnx6f314gHt7e39/ent9f3t7fH5/fXd7gHt9fX19enx+f313e39+fHx+fHx+fn14f358en6AfnV/gXx7eH98f3x6fH5/",
    "enx8fn5/e3h/gXp3goF+fICAfoCAgHx+gICAgIB+fXyBgH6AfoF8foCAfoB+foF8f36AgH5+gIB/f3+AgIB8foF8gIB+gH5+fn6A",
    "gH58foJ+foCAfn6AgICAfYCCfn6AfYKAfHyBfoB+gIF6gX5+fn6AgICAfoB+fYKCfYCAfn5+gn2CgIB8fX+AgH5+gIB+fnyDfn59",
    "gYN/e4B+gIB+fH6DfH6BhH18gIB+fn6CgH2AgH58gX5+gIB8f36BfnyDfn6Agn9/gH5+gH59hH2AfYKAgHx/foCAfn59hIB+fICA",
    "fn5/hIB8foCAf3p/gXx+g4F4f36DfH9/f3t+gXl3f4F6en6Cfnh8fn58fHx8fn96en98fHx8fn58en18fn56fH5/ent9fXt9f314",
    "fX5+fH5+fHt7f316fH98fH19e31/e3l9fH6AfHp8fn58en98fHx+f3p7fX96fXx/enx+fHx+fnx6fX97e319fXl9f3t5fX5+fHx8",
    "fH5/e3Z/f317e399e3t/fHx+fHx/fXp9fHx+fnx8f3x6fH5+fn59eHyBfHx/fXt9enx+fn17e318gH56en9/eH1+fnx8fn5+fX5+",
    "fHx/fXh9f316fX99eH1+fn58fn94f396f3x+fHuAf319f399fX9/fn6Bf318gYB+fn6Bf3p/gX98foF/fH6Bfn6AgICAfn99fXyF",
    "fn6Afn6Afn6BfX1/gX5+gIB+gIB+foCAf3t9g35+fIGAfnx+goB9gICAfn6Afn6AgH5+gX99fIGAfnx+gIB/eoGAfnuCgn1+gIB+",
    "fICCfX2Cgnt+gn2AgICAgHx/f31/f31/f31+fHuAf397fX99fX9/fXuAgHx8fn59fX99f317fX9/f399e39/f3t8gH56e4J/fX19",
    "fX2AfXt9f39/e32AfX1/f39/f399e3+BgH96f4CAfH6AgH58f4F/fH6AgH6AgH5+gICAfoCAgH6AgH6AgICAfn5+foF/fH6AfoCA",
    "gH5+f3yBf399fIGAfn6AgICAfnx+gICAfn99fICCfnx/gX96f4CAgH5/f3t9gH5+enx/fHx8fH58fH58fHx+fnx+fHp8fn96e3x+",
    "fnx8fn58en19fH58fn5+fn58fH5+fHx8fHx+fnx6fX18f3t4f4F8eH1+f3p8f314fX5+fnx8fH5+fHp/f317d3yCfX58fH16foB8",
    "enx+fnx6fX99eH1+fn58fn17en9+fH5+en1/fXh+gH19e4CAfneBe4B9fX19fX2Afnl+fYF9fX+AfHx8gIB5fYF/fX19f319f319",
    "f39/fX2Afnt9f4B7fX9/f39/fXt/f399e31/gHx6foB+eX6Afnt9f39/fX99f399e39/fX19f399e39/f397fX9/f399fX9/fnl+",
    "fnx8fH5+fHp/fHx8fIF8eH99fXp+fnx8fH99e319enx+fnp8f316fH5/ent8fn5+fnx9e319fXp9f3x6fX99e3t9fn58fH58fH98",
    "en5+fHx+fnx6fXx+f3p6f358fH5+fnx8gH19fX98foCAfn6AgH6AgH6Afn6AgH5+gH5+gIB8foCAgICAfn19f4F+gIB+fH6AgH96",
    "f4F+foCAf39/gIB+foF8fIGAfn6AgIB+foB+foCAfn5+gIB8foCAfoCAf4CAgH5+fn6AgH5+gIB+foCAfH6Afn2Cgn58foF+foCA",
    "fH6AgH6AgH58foCAgH9/f39/gIB+foB+foB+foF+fIGBfHyAgICAfYCAfoCAfn6AgH58foCAfoCBfHyBgH5+foB+foCAgH5+foB+",
    "fn6BfX1/gIB+foCAgH6Afn6AgIB/gIB+foCAgICAfn6AgH97fYGAfn6AgH9/gIB+foF8f36BfXx8fn58fH5+fHx8fn58fH99enx+",
    "f3p8fn96e31/f3h+g3h6fn5+en19eX1+fn1+fn58fH5+fH5+fXt7fH5+fn59e3l9f396en5+fn1+fnx6fX97en9+fHp8gXt4f3x8",
    "fH5+en1/e3t9f396en98f3p+fn58fn59eXt9fn5+fn58fH5+fn58fHx8f3x9enx/fHx/fXl5f398en99e3p/fnx6f3x6fn5+fHp+",
    "fnx9en99enyAfX9+gH5+foJ+fn5/fn5+gX5/e39/fX98gIB7goF8hH2CgH18ebNUZNc0uHGDb3eGd61ve4B9gXOafnuTXZhvfIh5",
    "jn+DY4l0k4hpg36VaIN/f6JagIt9k3Z/gnaOjEednWSNcXyOfX53goGLb4WAeI94gICBenqGfIR4e4GBfnqFeYV8foF9fnmDd4R2",
    "e4F8fn58en99doB6gX92fIJ+fHx3g356e319fX51fH5+eXl9f397e3l+fnV8fnt/dniBeXt+eX5+doB7e319eXx7fnx5fH55e4J5",
    "fnh4fn1/eXt9fXt7e319e3l/en99eH98g3d+fn58en18f3x8en6AfHx6f3x+fnx+fHx+fHx+fX99f3yBfn6AgH58f4F/fX1/gXp+",
    "hXmDfn5/f3p+hH2Cfn5+f4R/fn5+gH5+gICCfHyFd4OAfn5+gn5+fICAgXp/gH6AgIB+fIF/en+BfH9+foKAfYCAgHx9f36Dfn58",
    "gIB+gXx+gYF1g4N5gICAfn5+foB+gXx+gXyAgH6AgH5+gH6AfnyBf3qBgXx+gXyDfn5/fH+Bfn6AgICAfn6AgX19eoR8f39/f356",
    "fH5+fn19fX5+fHx+fnx8fHx+fHx+fHx/en19fX17fXp/fXp8f3x8fn58f3p6fn5+fHx8fnx8fnx+fnx+f3p6f3yBenp/fH58foB7",
    "fnx8fnx9fXp9f3x9enx+fH58f3p9fX19fXx8fH58fHx+fHx+fHx+fnx9enx+fn58fn56fX17fXt9fHx+fnx8fnx8fn58fHx/en18",
    "fnx8fn5+fnx8fn58fn58fH5+fHx/fH16foB/fXt9gX5+foCAfnyBfn6AgH9/gIB/en+Bfn6AgIB+foCAgH5+foCAgH5+gX58gIB+",
    "f399f35+gIB+gH58gICAf3+AgH5+gICAgH5+gIB/gICAfnx+gIB/f4CAfn5/fX9/foCAf4CAfn6AgIB+foCAfn6AgH5+fn6AgH5+",
    "f319gH58fn57foB+e35+fYB9e31/f39/fXt/f39+fn9/f319f39/fX19f39/fX1/f399fX9/fX1/fX2Ae3uAfX19fX99fX9/f319",
    "fX2AfX19e4F/f31+fHyAe31/f39/f319f31/f39/fXt/f319f399fX9/f35+fn6Afn6AgIB+fn6AgH58gIJ+gH96f4CAfn6AgH5+",
    "gICAfn6AgH58foCAfnyAgH6AgH9/f3+AgIB+foCAf39/gIB+foCAfn6AgICAfn6AgIB8foF+fn9/f31/fn6Afn5/fIF8foCAfH6B",
    "fICAf39/f4CAfn1/fX1/fX1/fYB8en1/fHx+fnx8fn5+fHp9fH5+fnx8fH58fnx8f3Z9gHl7f3x+fnx+fnx8fn58fHx8fH58fnx6",
    "fH5+fHx+fn58e3p/f3x6fH5+fn19fX19fn5+fHx/en6Ae359fYB7fX9/fX1/f35+f399fX19f319f399fX99fX2Afnt+fn1/fX19",
    "f39/f3t8fX9/fX19f39/fX2AfX57f399f39/fXt+fn5+fnx+fn2Ae31/f31+e35+fnx8f3x6f3p8fn5+fHx8fX17fX16f3t7fH5+",
    "fHp8fn5+fHx+fnx7fXt9fnx+fn56fH5+fHp8fn58fH5+fHx8fnx8fnx9fXt7fXx/fHx8fH58fHx8fnx8fH96fH5+fn1+fnx8fn5+",
    "fHx8fH58fH5+fnx6fn5+fHx8fH98fH58fH59f31+gH6AgH6AgH6AgH5+gIB+f398foCAgH5+gIB+fn6AgICAfn5+foCAfH6AgHx+",
    "gIB+fH6Bfn5+foCAf3+AgIB+foCAgICAfoB+fH+Bf3x+gICAgIB+foCAgICAfn5+gXx/f36Afn6AgIB+f399e39/f39/f319f39/",
    "f319gH17f39/fn5/f319f319f39/fX1+fH5+fX1/fX1/f319f31/f399fX9/f35+f39/fX1/f319f39/fX1/f39/f39/f3yAgICA",
    "gH5+fn6Afn6Afn6AgIB8foF+foCAgICAfn6Afn5+foCAgICAfnx/gX5+gICAfn6AgICAfnx+gIB/f3+AgH5+gICAf3+AgH5+gIB+",
    "foCAfn6AgH5+gX58foCAfn6AgIB+foB+foCAfn5+f399fX9/f319fX1+fn5+fHx8fH58fH98en6AeX58fnx8fHx+fHx+fnx8fn5+",
    "fnx+fH19en1/en99e319en1/fH16fH5+fX1+fnx8fHx+fnx6fn58f3p6fn5+fn56e31/fHx+fnx8fHx8fH5+fnx8fn58fH5+fnx8",
    "fHx8fn58en99e3t8fn5+fHx+fn58e3p/f3p7fX98fH5+fnx8f316fX98fH58fHx+fnx8fn5+fHx/fXp9f3x8fn5+fHx/fXp9fH5+",
    "fHx+fn58fH5+fHx+fn5+fHx+fn58fH5+fHx9f39/fX1+gIB/f39/f39/f3+AgIB+foCAfn6AgH5+gICAf39/f39/f39/"
);

const SAMPLE_RATE: u32 = 22050;

/// 用内嵌 PCM 采样在内存中生成完整 WAV 文件字节
pub(crate) fn wav_bytes() -> Vec<u8> {
    let pcm = STANDARD.decode(PCM_B64).unwrap_or_default();
    let mut out = Vec::with_capacity(44 + pcm.len());
    let data_len = pcm.len() as u32;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // 单声道
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes()); // byte rate = rate * 1ch * 1byte
    out.extend_from_slice(&1u16.to_le_bytes()); // block align
    out.extend_from_slice(&8u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&pcm);
    out
}

/// 传送门传输音效（裁掉开头静音的火花声，时长 4.29 秒，音量 82%）
const SPARK_WAV: &[u8] = include_bytes!("../assets/spark.wav");

static SPARK_LOOPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 同步传送门传输音效：on=true 时循环播放，on=false 时停止。
/// 只在状态切换时调用系统播放/停止，重复调用不会重播或打断其他提示音。
pub(crate) fn set_spark_loop(on: bool) {
    let was = SPARK_LOOPING.swap(on, std::sync::atomic::Ordering::Relaxed);
    #[cfg(windows)]
    unsafe {
        if on && !was {
            // SND_ASYNC | SND_NODEFAULT | SND_MEMORY | SND_LOOP
            windows_sys::Win32::Media::Audio::PlaySoundW(
                SPARK_WAV.as_ptr() as *const u16,
                std::ptr::null_mut(),
                0x0001 | 0x0002 | 0x0004 | 0x0008,
            );
        } else if !on && was {
            windows_sys::Win32::Media::Audio::PlaySoundW(
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
            );
        }
    }
    #[cfg(not(windows))]
    let _ = (on, was);
}

/// 播放提示音：直接用内存中的 WAV 播放，不落盘、不阻塞界面
pub(crate) fn play() {
    // PlaySound 同一时间只能播一段：先停掉传送门循环音效，避免完成提示音被随后停掉
    set_spark_loop(false);
    static WAV: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let wav: &'static [u8] = WAV.get_or_init(wav_bytes);
    std::thread::spawn(move || unsafe {
        windows_sys::Win32::Media::Audio::PlaySoundW(
            wav.as_ptr() as *const u16,
            std::ptr::null_mut(),
            0x0002 | 0x0004, // SND_NODEFAULT | SND_MEMORY
        );
    });
}
