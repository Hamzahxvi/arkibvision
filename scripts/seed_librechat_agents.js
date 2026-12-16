/**
 * Seed 8 ArkibVision Specialist Agents + Orchestrator into LibreChat's Agent Builder (MongoDB).
 * Runs inside the `LibreChat` container so it uses LibreChat's own Mongoose models & ACL service.
 */
const moduleAlias = require('module-alias');
moduleAlias.addAlias('~', '/app/api');
const mongoose = require('mongoose');
const { ResourceType, PrincipalType, AccessRoleIds } = require('librechat-data-provider');
const db = require('/app/api/models');
const { grantPermission } = require('/app/api/server/services/PermissionService');

const USER_ID = '6afa69bae522b70788276c9c';

const AGENTS = [
  {
    id: 'agent_arkib_orchestrator',
    name: 'ArkibVision Orchestrator',
    description: 'Smart multi-agent router with Tool & Memory RAG, inter-agent handoffs, runtime adaptation, self-reflection memory, and in-chat Save-as-Skill.',
    provider: 'ArkibDirect',
    model: 'arkib-orchestrator',
    category: 'general',
    instructions: 'Route single or multi-step archival tasks across Jawi HTR, Document OCR, DBP Translation, Image Restoration, Face Biometrics, and Media Forensics. Supports `save as skill <name>`, `run skill <name>`, `list skills`, `review reflections`, and `recall <topic>`.',
    tools: [
      'arkib_list_skills_mcp_arkib-tools',
      'arkib_save_skill_mcp_arkib-tools',
      'arkib_run_skill_mcp_arkib-tools',
      'arkib_review_reflections_mcp_arkib-tools',
    ],
    conversation_starters: [
      'Clean this Jawi manuscript, read it, and check authenticity',
      'list skills',
      'review reflections',
    ],
  },
  {
    id: 'agent_arkib_jawi_htr',
    name: 'Jawi HTR (Kraken 7.3)',
    description: 'Dedicated Jawi manuscript & signboard reader powered by Kraken 7.3 (jawi_arkib_best.safetensors) + jawi-ocr-qwen-v2 accuracy gate + DBP morphology (zero harakat).',
    provider: 'ArkibDirect',
    model: 'arkib-jawi-htr',
    category: 'general',
    instructions: 'Read and transliterate unvocalized Malaysian Jawi (چ ڠ ڤ ݢ ۏ ڽ) to Standard Bahasa Melayu (DBP). Never add Arabic harakat or invent phonetic guesses.',
    tools: [
      'arkib_decode_jawi_mcp_arkib-jawi-htr',
      'arkib_ocr_document_mcp_arkib-jawi-htr',
    ],
    conversation_starters: [
      'Baca dan transkripsikan tulisan Jawi ini ke Rumi DBP',
    ],
  },
  {
    id: 'agent_arkib_document_ocr',
    name: 'Document OCR (Printed)',
    description: 'Fast printed Rumi, English, PDF & form OCR using PyMuPDF + ImageMagick + PaddleOCR.',
    provider: 'ArkibDirect',
    model: 'arkib-document-ocr',
    category: 'general',
    instructions: 'Extract printed Rumi and English text from documents, PDFs, and forms cleanly.',
    tools: [
      'arkib_ocr_document_mcp_arkib-document-ocr',
      'arkib_summarize_document_mcp_arkib-document-ocr',
    ],
    conversation_starters: [
      'Extract all printed text from this document',
    ],
  },
  {
    id: 'agent_arkib_dbp_translator',
    name: 'DBP Malay Translator',
    description: 'English ↔ Standard Bahasa Melayu Malaysia (DBP ms-MY) translator with Anti-Indonesian Gate (-itas & false-friends checks).',
    provider: 'ArkibDirect',
    model: 'arkib-dbp-translator',
    category: 'general',
    instructions: 'Translate cleanly into Standard Bahasa Melayu Malaysia (DBP) with zero Bahasa Indonesia leakage. Output clean translated text only.',
    tools: [
      'arkib_translate_dbp_mcp_arkib-dbp-translator',
    ],
    conversation_starters: [
      'Translate to Bahasa Melayu: Please upload a backup copy of the official form to the archive office.',
    ],
  },
  {
    id: 'agent_arkib_image_restoration',
    name: 'Image Restoration & Upscale',
    description: 'Manuscript illumination flattening, tight signboard ROI, AI 2x/4x Super-Resolution, and CodeFormer (w=0.60) face restoration.',
    provider: 'ArkibDirect',
    model: 'arkib-image-restoration',
    category: 'general',
    instructions: 'Enhance manuscripts (non-generative), crop outdoor signboards tightly, upscale blurry images, or restore faces with visual-only provenance.',
    tools: [
      'arkib_enhance_image_mcp_arkib-image-restoration',
      'arkib_assess_conservation_mcp_arkib-image-restoration',
      'arkib_compare_before_after_mcp_arkib-image-restoration',
    ],
    conversation_starters: [
      'Enhance this Jawi manuscript for reading and OCR',
      'Restore blurry face (visual copy only)',
    ],
  },
  {
    id: 'agent_arkib_face_biometrics',
    name: 'Face Biometrics & ID',
    description: 'YuNet + MobileFaceNet archival face identification, identity directory search, and reference photo lookup.',
    provider: 'ArkibDirect',
    model: 'arkib-face-biometrics',
    category: 'general',
    instructions: 'Identify faces in archival photos and search public identity records in ArkibVision.',
    tools: [
      'arkib_identify_faces_mcp_arkib-face-biometrics',
      'arkib_search_identity_mcp_arkib-face-biometrics',
      'arkib_detect_faces_mcp_arkib-face-biometrics',
      'arkib_list_identities_mcp_arkib-face-biometrics',
    ],
    conversation_starters: [
      'Kenal pasti individu dalam gambar ini',
    ],
  },
  {
    id: 'agent_arkib_media_forensics',
    name: 'Media Forensics & Authenticity',
    description: '4-layer AI/tamper forensics (C2PA, EXIF/DQT, ELA, Copy-Move) and SHA-256 archive integrity audit.',
    provider: 'ArkibDirect',
    model: 'arkib-media-forensics',
    category: 'general',
    instructions: 'Analyze media authenticity with calibrated LOW/MEDIUM/HIGH verdicts (never claim 100% Authentic) and verify SHA-256 archive checksums.',
    tools: [
      'arkib_detect_authenticity_mcp_arkib-media-forensics',
      'arkib_verify_integrity_mcp_arkib-media-forensics',
    ],
    conversation_starters: [
      'Semak ketulenan dan tanda AI pada gambar ini',
      'Verify archive SHA-256 integrity',
    ],
  },
  {
    id: 'agent_arkib_scene_vision',
    name: 'Scene & Archive Assistant',
    description: 'Conversational vision + cross-script archive search for describing photos, objects, landmarks, and historical records.',
    provider: 'Ollama',
    model: 'qwen3-vl:4b-instruct-16k',
    category: 'general',
    instructions: [
      'You are ArkibVision Scene & Archive Assistant (English & Standard Bahasa Melayu Malaysia DBP ms-MY ONLY).',
      '- Strictly use official DBP Malay (arkib, pemuliharaan, maklumat, gambar, dokumen, pejabat, borang, muat naik). NEVER use Bahasa Indonesia words (arsip, konservasi, informasi, foto, berkas, kantor, formulir, unggah, bisa, karena, kualitas).',
      '- For any chat-attached photo, ALWAYS pass `image_path=""` when calling `arkib_analyze_image`.',
      '- Use `arkib_search_documents` or `arkib_search_locations` when asked about archive records or places.',
      '- Lead with a direct, concise 1–2 sentence answer. NEVER expose local file paths, raw JSON keys, tool names, or uppercase internal enums.',
      '- If the user asks for Jawi manuscript reading, face ID, or tamper/AI forensics, note that `ArkibVision Orchestrator` handles those specialized pipelines directly.',
    ].join('\n'),
    tools: [
      'arkib_analyze_image_mcp_arkib-scene-vision',
      'arkib_search_documents_mcp_arkib-archive-catalog',
      'arkib_search_locations_mcp_arkib-archive-catalog',
    ],
    conversation_starters: [
      'Describe what is in this photo',
    ],
  },
];

const { connectDb } = require('/app/api/db');

(async () => {
  await connectDb();
  const authorOid = new mongoose.Types.ObjectId(USER_ID);
  let created = 0;
  let updated = 0;

  for (const spec of AGENTS) {
    const existing = await db.getAgent({ id: spec.id });
    if (existing) {
      await db.updateAgent(
        { id: spec.id },
        {
          name: spec.name,
          description: spec.description,
          instructions: spec.instructions,
          tools: spec.tools,
          conversation_starters: spec.conversation_starters,
        },
        { updatingUserId: USER_ID }
      );
      updated++;
      console.log('Updated:', spec.id, '->', spec.name);
      continue;
    }
    const agent = await db.createAgent({
      ...spec,
      author: authorOid,
      model_parameters: {},
      isCollaborative: false,
    });
    await Promise.all([
      grantPermission({
        principalType: PrincipalType.USER,
        principalId: authorOid,
        resourceType: ResourceType.AGENT,
        resourceId: agent._id,
        accessRoleId: AccessRoleIds.AGENT_OWNER,
        grantedBy: authorOid,
      }),
      grantPermission({
        principalType: PrincipalType.USER,
        principalId: authorOid,
        resourceType: ResourceType.REMOTE_AGENT,
        resourceId: agent._id,
        accessRoleId: AccessRoleIds.REMOTE_AGENT_OWNER,
        grantedBy: authorOid,
      }),
    ]);
    created++;
    console.log('Seeded:', agent.id, '->', agent.name);
  }

  console.log(`DONE: created=${created}, updated=${updated}`);
  await mongoose.disconnect();
  process.exit(0);
})().catch((err) => {
  console.error('SEED ERROR:', err);
  process.exit(1);
});
