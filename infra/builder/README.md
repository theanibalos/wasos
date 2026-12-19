# Compilador Debian de WasOS

VM 270 en el nodo server. Tiene 24 vCPU, 64 GiB de RAM y un disco de 80 GiB en local. El tmpfs de /mnt/wasos-tmp usa hasta 28 GiB de la RAM de Debian bajo demanda. Aloja las copias temporales que generan las pruebas de retirada. El sistema, las cachés y el resultado de Cargo persisten. La VM se inicia manualmente tras reiniciar Proxmox.

## Uso diario desde la raíz de WasOS

```sh
./dev --remote build
./dev run
./dev --remote browser
./dev --remote check
./dev --remote test
```

La primera orden sincroniza el árbol local, incluidos cambios sin commit, compila con todas las features y descarga el binario. El escritorio utiliza el Nginx local. Las siguientes pruebas se ejecutan en Debian. La serie completa de pruebas de retirada es costosa. La copia remota en `~/wasos/src` es un espejo desechable y rsync elimina de ese espejo los archivos sincronizados que dejen de existir aquí. No se envían .git, infra ni target. El binario local necesita SDL3 y ALSA. El Xeon no tiene asignada la GPU del portátil.

## Administración desde infra/builder

La carpeta contiene Terraform, el proveedor bpg/proxmox 0.109.0, Ansible y la configuración local. No depende de otro proyecto de infraestructura.

- `terraform.tfvars` contiene proxmox_endpoint y proxmox_api_token. Se reutilizó el token existente.
- `private/id_ed25519` es la clave exclusiva para compilar por SSH. Para inicializar un clon nuevo, genera la pareja con `mkdir -m 700 private && ssh-keygen -t ed25519 -f private/id_ed25519 -N ''` y autorízala con `bash inventory.sh`.
- El acceso administrativo a Proxmox y el alta inicial de Debian usan la identidad SSH del operador en ~/.ssh. La clave privada personal no se copia al proyecto.

Los archivos privados viven solo en esta copia local, excluidos de Git y del espejo remoto. El script terraform.sh obtiene la CA del nodo mediante SSH con clave conocida para verificar el certificado de la API. No publicar planes, estado ni archivos de variables. Guardar una copia privada del estado si se traslada la administración a otro equipo.

```sh
terraform init
bash plan.sh
terraform show builder.plan
```

Aplicar un plan revisado con `bash terraform.sh apply builder.plan` solo cuando haya cambios intencionados. Si cambia la imagen latest, verificar y actualizar el SHA512 de Debian antes de un nuevo despliegue. El ciclo de vida de Terraform protege la VM frente a destrucción. Para renovar la dirección DHCP y verificar la clave pública SSH mediante el agente de Proxmox, ejecutar `bash inventory.sh` aquí. También reaplica Ansible. Requiere SSH a root del nodo con clave de host conocida y la clave id_ed25519 del operador.
