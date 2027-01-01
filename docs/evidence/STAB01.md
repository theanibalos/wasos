# STAB01 · Resistencia (en preparación)

## Propiedad y campaña

Sobre la línea base de [STAB02](STAB02.md), `crates/wasos-app/tests/stability.rs::stab01_headless_soak` mantiene una sesión ABI aislada y comprueba su señal de avance aproximadamente cada segundo; cada 20 segundos abre una aplicación `canvas.wasm`, realiza una concesión temporal y petición real en loopback, retira la sesión y provoca una caída controlada de su hijo en uno de cada tres ciclos. Observa RSS, FDs, identidad de procesos y ausencia de huérfanos con tolerancias fijadas en STAB02. No modifica datos del usuario ni usa internet externo. Registra el tiempo real monotónico y número de ciclos; una ejecución abreviada no cuenta como campaña de 24 h.

La primera campaña se prepara en un equipo cloud con la misma revisión de código (base `41de5a9` y correcciones locales), perfil headless con ABI 20, storage, filesystem, red loopback, nav, shell, input y surface. El ensayo cloud evita ocupar el equipo físico durante 24 h. GPU, media, diálogo físico, TLS público y matriz de hardware prolongada conservan validaciones separadas; no se cierra la estable solo con la campaña headless. El caso largo se activa explícitamente (`--ignored --exact stab01_headless_soak`), no en cada gate rápido.

## Estado

Preparado; aún no completado. Pendiente verificar piloto, iniciar 86 400 s y registrar resultados con archivo de salida, duración y estado final. Sin decisión de publicación.

## Cambio de destino · 2027-01-01

En la nube se compiló la versión corregida, pero el piloto no pudo observar el PID del auxiliar entre los descendientes del proceso de prueba (`descendants().contains(&pid)`); no se completó el piloto ni se inició la campaña. El entorno cloud se reinició, por lo que no era adecuado para conservar las evidencias del ensayo. Por elección del operador, se preparó el Debian remoto en una copia separada del árbol de compilación habitual, artefactos en tmpfs y logs persistentes. Se transfirió una cápsula de fuente SHA-256 `6ff8bb77df2f172f1b5e959ee0f30e04c1baf98f2ba350996b112fb9d9fa8c89`, `stability.rs` SHA-256 `8967a2c84095f8872caf2ceff6b5beff466b740ace7b96152ad9fdfd03839773`. El piloto de 60 s es prerrequisito al arranque automático de 86 400 s. Candidata en compilación; no hay resultado prolongado todavía.

## Piloto e inicio real · Debian remoto (2027-01-01)

Piloto de 60 s aprobado, 3 ciclos y 60 frames de avance de la sesión sana; RSS base 48 540 KiB, mediana final 48 732 KiB (+192 KiB), FDs host 8, hijo sano 5, ningún huérfano. El runner inició de forma no interactiva y persistente la campaña de 86 400 s a las 13:38:34 UTC; primer ciclo confirmado: RSS base 48 612 KiB, tras ciclo 48 804 KiB, FDs host 8, hijo sano 5, un descendiente esperado. Fin estimado 2027-01-02 13:38 UTC, pendiente resultado real. La campaña sigue en el servidor aunque la conexión SSH se cierre; la comprobación requiere conectividad al servidor. El cierre global de STAB01 depende de la duración observada, resultados y alcance físico pendiente.
