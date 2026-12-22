<script setup lang="ts">
import { useFileViewer } from '../context'

const { assetUrl } = useFileViewer()
</script>

<template>
  <div class="p-8 flex items-center justify-center">
    <audio :src="assetUrl" controls class="w-full max-w-lg" />
  </div>
</template>
