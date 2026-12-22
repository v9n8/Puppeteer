<script setup lang="ts">
import { useFileViewer } from '../context'

const { assetUrl } = useFileViewer()
</script>

<template>
  <div class="flex items-center justify-center bg-black">
    <video :src="assetUrl" controls class="max-w-full max-h-[85vh]" />
  </div>
</template>
